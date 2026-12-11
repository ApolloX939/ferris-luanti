//! A form, such as the inventory screen, as Luanti draws it
//! (`guiFormSpecMenu.cpp` and `guiInventoryList.cpp`).
//!
//! Where things go is worked out by [`Formspec::layout`], in units of an
//! inventory slot; here they are drawn with so many pixels to the slot.

mod style;
mod text;

use std::collections::{BTreeMap, HashMap};

use ferris_luanti_proto::formspec::{
    Element, FieldKind, Formspec, ListLocation, Placed, Pos, Size, TableColumn, TooltipTarget,
    unescape,
};
use ferris_luanti_proto::hud::HudElement;
use ferris_luanti_proto::inventory::ItemStack;
use ferris_luanti_proto::object::ObjectProperties;
use ferris_luanti_proto::text::translate_without_catalog;
use ferris_luanti_proto::wire::V3f;

use super::layer::{self, Look, Rect};
use super::{Context, Resources, Screen, font, rich};
use crate::camera::Camera;
use crate::color;
use crate::image::{Image, Rgba};
use crate::picture;
use crate::scene::{self, Item};
use style::{Style, Styles, kind_of};
use text::TableLook;

/// The widest and tallest a form is drawn, in pixels.
const MAX_SIDE: f32 = 4096.0;

/// How far past the window, in slots, something placed there is still drawn.
const REACH: f32 = 4.0;

/// Luanti's own colors, until a form names others.
const BACKGROUND: Rgba = [0, 0, 0, 140];
const FULL_SCREEN: Rgba = [0, 0, 0, 180];
const SLOT: Rgba = [128, 128, 128, 255];

/// Half the height of a button in the old coordinates, in slots.
const OLD_BUTTON: f32 = 15.0 / 13.0 * 0.35;

/// The colors of a button, as Luanti sets its skin.
const FACE: Rgba = [85, 85, 85, 185];
const LIGHT_EDGE: Rgba = [30, 30, 30, 255];
const SHADOW_EDGE: Rgba = [0, 0, 0, 255];
const DARK_EDGE: Rgba = [50, 50, 50, 101];

/// Of text fields, scrollbars' handles and tabs.
const FIELD: Rgba = [128, 128, 128, 255];
const TRACK: Rgba = [40, 40, 40, 255];
const HANDLE: Rgba = [110, 110, 110, 255];
const TAB: Rgba = [60, 60, 60, 255];
const CURRENT_TAB: Rgba = [100, 100, 100, 255];

/// How far a scrollbar goes, unless the form says otherwise.
const SCROLL_END: f32 = 1000.0;

/// How far a scroll container moves for one step of its scrollbar, in slots,
/// unless it says otherwise.
const SCROLL_STEP: f32 = 0.1;

/// How far away a model is seen from, in its own sizes: far enough that it is
/// nearly straight on.
const MODEL_DISTANCE: f32 = 1000.0;

/// A form has none of the elements a server puts on the screen.
static NO_ELEMENTS: BTreeMap<u32, HudElement> = BTreeMap::new();

/// A form drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    /// The window, see-through where the form's colors are.
    pub image: Image,
    /// The color of the whole screen behind it, if the form has one.
    pub behind: Option<Rgba>,
    /// What there is to say of the places the pointer may be on.
    pub tips: Vec<Tip>,
    /// The inventory slots that can be seen, empty ones too.
    pub slots: Vec<Slot>,
    /// The window in the picture: left, top, right and bottom, in pixels.
    /// What is outside it and not a slot is outside the form.
    pub window: [i32; 4],
    /// What can be seen that takes input, other than slots.
    pub controls: Vec<Control>,
}

/// Where something that takes input is in the picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    /// The part: left, top, right and bottom, in pixels.
    pub area: [i32; 4],
    /// The element's name.
    pub name: String,
    /// What it is.
    pub kind: ControlKind,
}

/// What a [`Control`] is, with how it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlKind {
    /// A button of any sort.
    Button,
    /// A field that can be written in.
    Field {
        /// Whether it takes lines.
        multiline: bool,
        /// Whether what is written is not shown.
        password: bool,
        /// What is in it.
        text: String,
    },
    /// A checkbox with its label.
    Checkbox {
        /// Whether it is ticked.
        ticked: bool,
    },
    /// A dropdown.
    Dropdown {
        /// Its choices.
        items: Vec<String>,
        /// Which is chosen, counting from 0.
        chosen: Option<usize>,
    },
    /// One of a tab header's tabs.
    Tab {
        /// Which, counting from 1.
        index: usize,
    },
    /// A whole text list or table, which may have more rows than show.
    Rows {
        /// The first row shown, counting from 0.
        first: usize,
        /// The most the first can be.
        most: usize,
    },
    /// A row of a text list or table.
    Row {
        /// Which, counting from 1.
        index: usize,
    },
    /// A scrollbar.
    Scrollbar {
        /// Whether it runs up and down.
        vertical: bool,
        /// Where it is.
        value: i32,
        /// Its ends.
        min: i32,
        /// Its ends.
        max: i32,
    },
}

/// Where a slot of a list is in the picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// The slot: left, top, right and bottom, in pixels.
    pub area: [i32; 4],
    /// The inventory, as the form names it.
    pub location: ListLocation,
    /// The list in it.
    pub list: String,
    /// The slot in the list, counting from 0.
    pub index: usize,
}

/// What is said of a part of the window while the pointer is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tip {
    /// The part: left, top, right and bottom, in pixels.
    pub area: [i32; 4],
    /// What is said.
    pub text: String,
}

/// How slots look, which a form may change.
#[derive(Debug, Clone)]
struct Slots {
    color: Rgba,
    border: Option<Rgba>,
    image: Option<String>,
}

/// A form being drawn.
struct Painting<'a, 'b, 'i> {
    context: Context<'a, 'b>,
    /// How many pixels the side of a slot is.
    slot: f32,
    /// Whether the form is in real coordinates.
    real: bool,
    lists: &'a dyn Fn(&ListLocation, &str) -> Option<&'i [ItemStack]>,
    slots: Slots,
    controls: Vec<Control>,
    rows: HashMap<String, usize>,
    places: Vec<Slot>,
    tips: Vec<Tip>,
    styles: Styles,
    /// The `tablecolumns[]` and `tableoptions[]` for the tables to come.
    columns: Vec<TableColumn>,
    table_look: TableLook,
    /// The least and most of the scrollbars to come.
    range: (f32, f32),
}

/// How large the picture of `spec` is, in slots: its window together with what
/// is placed past it. `None` if the form does not say how large it is.
pub fn size(spec: &Formspec) -> Option<Size> {
    let layout = spec.layout();
    let size = layout.size?;
    let (origin, end) = extent(&scrolled(&layout.items, &spec.elements), size);
    Some(Size {
        w: end.x - origin.x,
        h: end.y - origin.y,
    })
}

/// Draws `spec` as [`draw_scrolled`] does, its lists and tables where their
/// chosen rows can be seen.
pub fn draw<'r, 'i>(
    spec: &Formspec,
    slot: u32,
    lists: &dyn Fn(&ListLocation, &str) -> Option<&'i [ItemStack]>,
    resources: &mut Resources<'r>,
) -> Option<Drawn> {
    draw_scrolled(spec, slot, lists, &HashMap::new(), resources)
}

/// Draws `spec` with `slot` pixels to the side of an inventory slot. `lists`
/// gives the items of an inventory's list, if it is known. `None` if the form
/// does not say how large it is. `rows` has the first row to show of the
/// text lists and tables scrolled, by name.
pub fn draw_scrolled<'r, 'i>(
    spec: &Formspec,
    slot: u32,
    lists: &dyn Fn(&ListLocation, &str) -> Option<&'i [ItemStack]>,
    rows: &HashMap<String, usize>,
    resources: &mut Resources<'r>,
) -> Option<Drawn> {
    let layout = spec.layout();
    let size = layout.size?;
    let slot = slot.max(1) as f32;
    let side = |units: f32| (units * slot).round().clamp(1.0, MAX_SIDE) as u32;
    // what is in a scroll container is where its scrollbar has it
    let mut placed = scrolled(&layout.items, &spec.elements);
    // the picture holds the window and what is placed past it, such as tabs
    let (origin, end) = extent(&placed, size);
    shift(&mut placed, origin);
    let mut image = Image::new(side(end.x - origin.x), side(end.y - origin.y), [0; 4]);
    let corner = |units: f32| (units * slot).round() as i32;
    let window_area = Rect::new(
        corner(-origin.x),
        corner(-origin.y),
        side(size.w) as i32,
        side(size.h) as i32,
    );

    let (mut background, mut full_screen) = (BACKGROUND, FULL_SCREEN);
    let (mut window, mut screen) = (true, false);
    for element in &spec.elements {
        if let Element::BgColor {
            color: named,
            fullscreen,
            fullscreen_color,
        } = element
        {
            background = named
                .as_deref()
                .and_then(color::parse)
                .unwrap_or(background);
            (window, screen) = match fullscreen.as_deref() {
                Some("both") => (true, true),
                Some("neither") => (false, false),
                Some(yes) if !yes.is_empty() || spec.version < 3 => {
                    let full = matches!(yes, "true" | "yes" | "y" | "1");
                    (!full, full)
                }
                _ => (window, screen),
            };
            full_screen = fullscreen_color
                .as_deref()
                .and_then(color::parse)
                .unwrap_or(full_screen);
        }
    }
    if window {
        layer::fill(&mut image, window_area, background);
    }

    // the item drawing is the HUD's, which wants to know of a screen
    let nothing = Screen {
        scale: 1.0,
        elements: &NO_ELEMENTS,
        flags: 0,
        pointing_at_object: false,
        camera: Camera::at(V3f::default()),
        position: V3f::default(),
        inventory: None,
        hotbar_slots: 0,
        selected: 0,
        held_light: [1.0; 3],
        tint: [0; 4],
        chat: &[],
        hotbar_image: "",
        hotbar_selected_image: "",
    };
    let mut painting = Painting {
        context: Context {
            image: &mut image,
            screen: nothing,
            res: resources,
            textures: HashMap::new(),
        },
        slot,
        real: spec.uses_real_coordinates(),
        lists,
        slots: Slots {
            color: SLOT,
            border: None,
            image: None,
        },
        tips: Vec::new(),
        places: Vec::new(),
        controls: Vec::new(),
        rows: rows.clone(),
        styles: Styles::of(&spec.elements),
        columns: Vec::new(),
        table_look: TableLook::default(),
        range: (0.0, SCROLL_END),
    };
    // list colors have no place, so they are not in the layout
    for element in &spec.elements {
        painting.settings(element);
    }
    for item in &placed {
        painting.background(item, window_area);
    }
    for group in placed.chunk_by(|a, b| a.clip == b.clip) {
        painting.group(group);
    }
    painting.tooltips(&spec.elements, &placed);
    let (tips, slots) = (painting.tips, painting.places);
    let controls = painting.controls;
    let window = [
        window_area.x0,
        window_area.y0,
        window_area.x1,
        window_area.y1,
    ];
    Some(Drawn {
        slots,
        window,
        controls,
        image,
        behind: screen.then_some(full_screen),
        tips,
    })
}

impl Painting<'_, '_, '_> {
    fn pixels(&self, units: f32) -> i32 {
        (units * self.slot).round() as i32
    }

    /// The pixels from `pos` that are `size` large.
    fn area(&self, pos: Pos, size: Size) -> Rect {
        let (x, y) = (self.pixels(pos.x), self.pixels(pos.y));
        Rect::new(x, y, self.pixels(size.w), self.pixels(size.h))
    }

    /// Takes in what changes how things look and has no place itself.
    fn settings(&mut self, element: &Element) {
        match element {
            Element::ListColors { slot, border, .. } => {
                self.slots.color = color::parse(slot).unwrap_or(self.slots.color);
                self.slots.border = border.as_deref().and_then(color::parse);
            }
            Element::ListImages { slot, .. } => {
                self.slots.image = slot.clone().filter(|name| !name.is_empty());
            }
            Element::TableColumns(columns) => self.columns.clone_from(columns),
            Element::TableOptions(options) => self.table_look.say(options),
            Element::ScrollbarOptions(options) => {
                for (name, value) in options {
                    match (name.as_str(), value.parse()) {
                        ("min", Ok(least)) => self.range.0 = least,
                        ("max", Ok(most)) => self.range.1 = most,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// A background, which goes behind everything else. `window` is where the
    /// window is.
    fn background(&mut self, item: &Placed<'_>, window: Rect) {
        let Element::Background {
            pos,
            texture,
            auto_clip,
            middle,
            ..
        } = item.element
        else {
            return;
        };
        let area = match (item.pos, item.size) {
            (Some(at), Some(size)) => self.area(at, size),
            // with the old coordinates, how far past the form is in pixels
            _ if *auto_clip => {
                let (x, y) = (pos.x as i32, pos.y as i32);
                Rect {
                    x0: window.x0 - x,
                    y0: window.y0 - y,
                    x1: window.x1 + x,
                    y1: window.y1 + y,
                }
            }
            _ => return,
        };
        self.picture(texture, middle.as_deref(), area);
    }

    /// Draws elements that are cut to the same part of the window.
    fn group(&mut self, group: &[Placed<'_>]) {
        let Some((pos, size)) = group.first().and_then(|item| item.clip) else {
            for item in group {
                self.element(item);
            }
            return;
        };
        let clip = self.area(pos, size);
        let (width, height) = (self.context.image.width(), self.context.image.height());
        // drawn apart, and then only what is inside put on the window
        let window = std::mem::replace(self.context.image, Image::new(width, height, [0; 4]));
        let (tips, places) = (self.tips.len(), self.places.len());
        let controls = self.controls.len();
        for item in group {
            self.element(item);
        }
        let layer = std::mem::replace(self.context.image, window);
        layer::blit(self.context.image, &layer, clip, clip, [255; 4], None);
        let inside = self.controls.split_off(controls);
        self.controls
            .extend(inside.into_iter().filter_map(|mut control| {
                control.area = within(control.area, clip)?;
                Some(control)
            }));
        let inside = self.places.split_off(places);
        self.places
            .extend(inside.into_iter().filter_map(|mut slot| {
                slot.area = within(slot.area, clip)?;
                Some(slot)
            }));
        let inside = self.tips.split_off(tips);
        self.tips.extend(inside.into_iter().filter_map(|mut tip| {
            tip.area = within(tip.area, clip)?;
            Some(tip)
        }));
    }

    /// A model of the server's media, turned and as large as fits.
    fn model(&mut self, mesh: &str, textures: &[String], turned: Option<Pos>, area: Rect) {
        let turned = turned.unwrap_or_default();
        let properties = ObjectProperties {
            visual: "mesh".to_string(),
            mesh: mesh.to_string(),
            textures: textures.iter().map(|name| unescape(name)).collect(),
            ..ObjectProperties::default()
        };
        let bones = BTreeMap::new();
        let object = scene::Object {
            position: V3f::default(),
            velocity: V3f::default(),
            rotation: V3f {
                x: turned.x,
                y: turned.y,
                z: 0.0,
            },
            is_player: false,
            properties: &properties,
            texture_modifier: "",
            playing: &[],
            bones: &bones,
            sprite: None,
            attached: None,
            hidden: false,
        };
        let res = &mut *self.context.res;
        let seen = scene::of_world(
            &[],
            &[object],
            &Camera::at(V3f::default()),
            |id| (res.definition)(id),
            &mut *res.items,
            &mut *res.media,
            scene::Light::Full,
        );
        let corners = || {
            seen.faces
                .iter()
                .flat_map(|face| face.corners.iter())
                .map(|corner| [corner.position.x, corner.position.y, corner.position.z])
        };
        let Some(first) = corners().next() else {
            return;
        };
        let (low, high) = corners().fold((first, first), |(low, high), at| {
            (
                std::array::from_fn(|i| low[i].min(at[i])),
                std::array::from_fn(|i| high[i].max(at[i])),
            )
        });
        let middle: [f32; 3] = std::array::from_fn(|i| (low[i] + high[i]) / 2.0);
        let (w, h) = (area.width().max(1) as u32, area.height().max(1) as u32);
        let aspect = w as f32 / h as f32;
        // half the height that has to be seen, with a little room
        let half = ((high[1] - low[1]) / 2.0)
            .max((high[0] - low[0]) / 2.0 / aspect)
            .max(f32::EPSILON)
            * 1.05;
        let far = half * MODEL_DISTANCE;
        let mut camera = Camera::at(V3f {
            x: middle[0],
            y: middle[1],
            z: middle[2] - far,
        });
        // as for item icons, undoing what a narrow picture adds
        let widening = (1.6 / aspect).sqrt().clamp(1.0, 1.4);
        camera.fov = (2.0 * (half / far).atan() / widening).to_degrees();
        let media = &mut *self.context.res.media;
        let picture = picture::take(&seen, &camera, w, h, [0; 4], |name| media(name));
        let whole = Rect::new(0, 0, w as i32, h as i32);
        layer::blit(self.context.image, &picture, whole, area, [255; 4], None);
    }

    fn element(&mut self, item: &Placed<'_>) {
        let Some(pos) = item.pos else {
            return;
        };
        let area = item.size.map(|size| self.area(pos, size));
        match item.element {
            Element::List {
                location,
                name,
                size,
                start,
                ..
            } => self.list(location, name, pos, *size, *start),
            Element::Image {
                texture, middle, ..
            } => {
                // an image without a size is as large as its texture
                let area = area.or_else(|| {
                    let texture = self.context.texture(texture)?;
                    let (w, h) = (texture.width() as i32, texture.height() as i32);
                    Some(Rect::new(self.pixels(pos.x), self.pixels(pos.y), w, h))
                });
                if let Some(area) = area {
                    self.picture(texture, middle.as_deref(), area);
                }
            }
            Element::AnimatedImage {
                texture,
                frames,
                frame_start,
                ..
            } => {
                if let Some(area) = area {
                    self.frame(texture, *frames, *frame_start, area);
                }
            }
            Element::ItemImage { item, .. } => {
                if let Some(area) = area {
                    self.item(item, area);
                }
            }
            Element::Button { name, label, .. } => {
                if let Some(area) = area {
                    self.control(area, name, ControlKind::Button);
                    let style = self.style(item.element);
                    self.face(&style, area, true);
                    self.button_text(&style, label, area);
                }
            }
            Element::ButtonKey { key, .. } => {
                if let Some(area) = area {
                    let style = self.style(item.element);
                    self.face(&style, area, true);
                    let key = key.trim_start_matches("KEY_");
                    self.button_text(&style, key, area);
                }
            }
            Element::ImageButton {
                name,
                texture,
                label,
                draw_border,
                ..
            } => {
                if let Some(area) = area {
                    self.control(area, name, ControlKind::Button);
                    let style = self.style(item.element);
                    self.face(&style, area, *draw_border);
                    self.picture(texture, None, area);
                    self.button_text(&style, label, area);
                }
            }
            Element::ItemImageButton {
                name,
                item: shown,
                label,
                ..
            } => {
                if let Some(area) = area {
                    self.control(area, name, ControlKind::Button);
                    let style = self.style(item.element);
                    self.face(&style, area, true);
                    self.item(shown, area);
                    self.button_text(&style, label, area);
                    self.item_tip(shown, area);
                }
            }
            Element::Field {
                label,
                default,
                kind,
                name,
                ..
            } => {
                if let Some(area) = area {
                    let style = self.style(item.element);
                    // one without a name is only to be read
                    let boxed =
                        !name.is_empty() && style.get("border").is_none_or(|b| b != "false");
                    self.field(&style, label, default, *kind, area, boxed);
                    if !name.is_empty() {
                        let kind = ControlKind::Field {
                            multiline: *kind == FieldKind::TextArea,
                            password: *kind == FieldKind::Password,
                            text: default.clone(),
                        };
                        self.control(area, name, kind);
                    }
                }
            }
            Element::Checkbox {
                name,
                label,
                selected,
                ..
            } => {
                let area = self.checkbox(label, *selected, pos);
                let kind = ControlKind::Checkbox { ticked: *selected };
                self.control(area, name, kind);
            }
            Element::Dropdown {
                name,
                items,
                selected,
                ..
            } => {
                if let Some(area) = area {
                    let kind = ControlKind::Dropdown {
                        items: items.clone(),
                        chosen: selected.unwrap_or(1).checked_sub(1),
                    };
                    self.control(area, name, kind);
                    // counted from 1; without a number, the first
                    let chosen = selected
                        .unwrap_or(1)
                        .checked_sub(1)
                        .and_then(|i| items.get(i));
                    let style = self.style(item.element);
                    self.face(&style, area, true);
                    let side = area.height();
                    let text = Rect {
                        x1: area.x1 - side,
                        ..area
                    };
                    self.button_text(&style, chosen.map_or("", String::as_str), text);
                    let arrow = Rect {
                        x0: area.x1 - side,
                        ..area
                    };
                    self.button_text(&Style::new(), "v", arrow);
                }
            }
            Element::Scrollbar {
                name,
                value,
                vertical,
                ..
            } => {
                if let Some(area) = area {
                    let (min, max) = self.range;
                    let kind = ControlKind::Scrollbar {
                        vertical: *vertical,
                        value: *value,
                        min: min as i32,
                        max: max as i32,
                    };
                    self.control(area, name, kind);
                    self.scrollbar(area, *value, *vertical);
                }
            }
            Element::TabHeader {
                name,
                captions,
                current,
                ..
            } => {
                if let Some(area) = area {
                    for (i, tab) in self.tabs(captions, *current, area).into_iter().enumerate() {
                        self.control(tab, name, ControlKind::Tab { index: i + 1 });
                    }
                }
            }
            Element::TextList {
                name,
                items,
                selected,
                transparent,
                ..
            } => {
                if let Some(area) = area {
                    let first = self.rows_of(name, items.len(), *selected, area);
                    self.text_list(items, *selected, area, *transparent, first);
                }
            }
            Element::Table {
                name,
                cells,
                selected,
                ..
            } => {
                if let Some(area) = area {
                    let (columns, look) = (self.columns.clone(), self.table_look);
                    let count = cells.len().div_ceil(columns.len().max(1));
                    let first = self.rows_of(name, count, *selected, area);
                    self.table(&columns, look, cells, *selected, area, first);
                }
            }
            Element::Hypertext { text, .. } => {
                if let Some(area) = area {
                    self.hypertext(text, area);
                }
            }
            Element::Model {
                mesh,
                textures,
                rotation,
                ..
            } => {
                if let Some(area) = area {
                    self.model(mesh, textures, *rotation, area);
                }
            }
            Element::Box { color, .. } => {
                if let Some(area) = area
                    && let Some(color) = boxed(color)
                {
                    layer::fill(self.context.image, area, color);
                }
            }
            Element::Label { text, size, .. } => match (size, area) {
                (Some(_), Some(area)) => self.paragraph(text, area),
                _ => self.label(text, pos),
            },
            Element::VertLabel { text, .. } => {
                let letters: Vec<String> = translate_without_catalog(text)
                    .chars()
                    .filter(|c| !c.is_control())
                    .map(String::from)
                    .collect();
                let x = self.pixels(pos.x + 0.5) - self.look().scale as i32 * 3;
                let y = self.pixels(pos.y);
                self.write(&letters.join("\n"), [x, y]);
            }
            _ => {}
        }
    }

    fn control(&mut self, area: Rect, name: &str, kind: ControlKind) {
        self.controls.push(Control {
            area: [area.x0, area.y0, area.x1, area.y1],
            name: name.into(),
            kind,
        });
    }

    /// Notes where a list or table of `count` rows has its rows, and says
    /// which is the first to show.
    fn rows_of(&mut self, name: &str, count: usize, chosen: usize, area: Rect) -> usize {
        let (_, down) = self.cell();
        let high = (area.height() / down).max(0) as usize;
        let most = count.saturating_sub(high);
        let first = self
            .rows
            .get(name)
            .copied()
            // so that the chosen one can be seen
            .unwrap_or_else(|| chosen.saturating_sub(high.max(1)))
            .min(most);
        self.control(area, name, ControlKind::Rows { first, most });
        for (shown, row) in (first..count).take(high).enumerate() {
            let top = area.y0 + shown as i32 * down;
            let line = Rect::new(area.x0, top, area.width(), down);
            self.control(line, name, ControlKind::Row { index: row + 1 });
        }
        first
    }

    fn style(&self, element: &Element) -> Style {
        self.styles.get(element).cloned().unwrap_or_default()
    }

    /// What a button's text lies on: the style's picture, or else Luanti's
    /// own face unless it is to have no border.
    fn face(&mut self, style: &Style, area: Rect, border: bool) {
        let border = style
            .get("border")
            .map_or(border, |said| matches!(said.as_str(), "true" | "yes"));
        if let Some(image) = style.get("bgimg").filter(|name| !name.is_empty()) {
            let middle = style.get("bgimg_middle").map(String::as_str);
            self.picture(image, middle, area);
        } else if border {
            let face = style
                .get("bgcolor")
                .and_then(|text| color::parse(text))
                .unwrap_or(FACE);
            let Rect { x0, y0, x1, y1 } = area;
            let image = &mut *self.context.image;
            let edge = |x0, y0, x1, y1| Rect { x0, y0, x1, y1 };
            layer::fill(image, edge(x0 + 1, y0 + 1, x1 - 1, y1 - 1), face);
            layer::fill(image, edge(x0, y0, x1, y0 + 1), LIGHT_EDGE);
            layer::fill(image, edge(x0, y0 + 1, x0 + 1, y1), LIGHT_EDGE);
            layer::fill(image, edge(x1 - 1, y0 + 1, x1, y1), DARK_EDGE);
            layer::fill(image, edge(x0 + 1, y1 - 1, x1 - 1, y1), DARK_EDGE);
            layer::fill(image, edge(x0 + 1, y1 - 2, x1 - 1, y1 - 1), SHADOW_EDGE);
            layer::fill(image, edge(x1 - 2, y0 + 1, x1 - 1, y1 - 2), SHADOW_EDGE);
        }
        if let Some(image) = style.get("fgimg").filter(|name| !name.is_empty()) {
            let middle = style.get("fgimg_middle").map(String::as_str);
            self.picture(image, middle, area);
        }
    }

    /// How wide a character is, and how high a line, in pixels.
    fn cell(&self) -> (i32, i32) {
        let scale = self.look().scale;
        (
            (font::CELL[0] * scale) as i32,
            (font::CELL[1] * scale) as i32,
        )
    }

    /// A text field with what it starts with, and its label above.
    fn field(
        &mut self,
        style: &Style,
        label: &str,
        text: &str,
        kind: FieldKind,
        area: Rect,
        boxed: bool,
    ) {
        let (cell, down) = self.cell();
        if boxed {
            layer::fill(self.context.image, area, FIELD);
        }
        let mut look = self.look();
        if let Some(color) = style.get("textcolor").and_then(|text| color::parse(text)) {
            look.color = color;
        }
        let shown = match kind {
            FieldKind::Password => "*".repeat(text.chars().count()),
            _ => text.to_string(),
        };
        let inside = Rect {
            x0: area.x0 + cell / 2,
            x1: area.x1 - cell / 2,
            ..area
        };
        if kind == FieldKind::TextArea {
            self.paragraph(&shown, inside);
        } else {
            let across = (inside.width() / cell).max(0) as usize;
            let line = rich::lines(&shown, look.color).swap_remove(0);
            let at = [inside.x0, area.y0 + (area.height() - down) / 2];
            let line = &line[..line.len().min(across)];
            rich::draw(self.context.image, line, at, look);
        }
        self.write(label, [area.x0, area.y0 - down]);
    }

    /// A box, ticked or not, with its label beside it. `pos` is the middle
    /// of its left side.
    fn checkbox(&mut self, label: &str, ticked: bool, pos: Pos) -> Rect {
        let (_, side) = self.cell();
        let (x, y) = (self.pixels(pos.x), self.pixels(pos.y) - side / 2);
        let area = Rect::new(x, y, side, side);
        layer::fill(self.context.image, area, TRACK);
        if ticked {
            let at = |across: i32, down: i32| [x + side * across / 8, y + side * down / 8];
            for lift in [0, 1] {
                let raise = |[x, y]: [i32; 2]| [x, y - lift];
                let image = &mut *self.context.image;
                layer::line(image, raise(at(1, 4)), raise(at(3, 6)), [255; 4]);
                layer::line(image, raise(at(3, 6)), raise(at(7, 2)), [255; 4]);
            }
        }
        self.write(label, [x + side + side / 4, y]);
        let (cell, _) = self.cell();
        let words = cell * rich::lines(label, [255; 4])[0].len() as i32;
        Rect::new(x, y, side + side / 4 + words, side)
    }

    /// A track with its handle where `value` is.
    fn scrollbar(&mut self, area: Rect, value: i32, vertical: bool) {
        layer::fill(self.context.image, area, TRACK);
        let (length, thick) = if vertical {
            (area.height(), area.width())
        } else {
            (area.width(), area.height())
        };
        let handle = thick.min(length);
        let (least, most) = self.range;
        let part = ((value as f32 - least) / (most - least).max(1.0)).clamp(0.0, 1.0);
        let from = ((length - handle) as f32 * part).round() as i32;
        let handle = if vertical {
            Rect::new(area.x0, area.y0 + from, thick, handle)
        } else {
            Rect::new(area.x0 + from, area.y0, handle, thick)
        };
        layer::fill(self.context.image, handle, HANDLE);
    }

    /// Tabs side by side, each as wide as its words.
    fn tabs(&mut self, captions: &[String], current: usize, area: Rect) -> Vec<Rect> {
        let mut places = Vec::new();
        let (mut cell, mut down) = self.cell();
        let mut look = self.look();
        let lines: Vec<_> = captions
            .iter()
            .map(|caption| rich::lines(caption, [255; 4]).swap_remove(0))
            .collect();
        // the font is wider than Luanti's: where the tabs would run off the
        // form, they are written at its own size
        let across: i32 = lines.iter().map(|l| cell * (l.len() as i32 + 2) + 1).sum();
        if across > area.width() {
            look.scale = 1;
            (cell, down) = (font::CELL[0] as i32, font::CELL[1] as i32);
        }
        let mut x = area.x0;
        for (i, line) in lines.iter().enumerate() {
            let width = cell * (line.len() as i32 + 2);
            let tab = Rect::new(x, area.y0, width, area.height());
            let color = if i + 1 == current { CURRENT_TAB } else { TAB };
            layer::fill(self.context.image, tab, color);
            let at = [x + cell, area.y0 + (area.height() - down) / 2];
            rich::draw(self.context.image, line, at, look);
            places.push(tab);
            x += width + 1;
        }
        places
    }

    /// Text in the middle of a button.
    fn button_text(&mut self, style: &Style, text: &str, area: Rect) {
        let mut look = self.look();
        if let Some(color) = style.get("textcolor").and_then(|text| color::parse(text)) {
            look.color = color;
        }
        let (cell, down) = (
            (font::CELL[0] * look.scale) as i32,
            (font::CELL[1] * look.scale) as i32,
        );
        let lines = rich::lines(text, look.color);
        let mut y = area.y0 + (area.height() - down * lines.len() as i32) / 2;
        for line in lines {
            let x = area.x0 + (area.width() - cell * line.len() as i32) / 2;
            rich::draw(self.context.image, &line, [x, y], look);
            y += down;
        }
    }

    fn item_tip(&mut self, text: &str, area: Rect) {
        let mut words = text.split_whitespace();
        let Some(name) = words.next() else {
            return;
        };
        let mut stack = ItemStack::empty();
        stack.name = name.to_string();
        stack.count = 1;
        let text = said_of(&stack, &mut *self.context.res.items);
        self.tip(area, text);
    }

    fn tip(&mut self, area: Rect, text: String) {
        self.tips.push(Tip {
            area: [area.x0, area.y0, area.x1, area.y1],
            text,
        });
    }

    /// The form's own tooltips, for a named element or a part of the window.
    fn tooltips(&mut self, elements: &[Element], placed: &[Placed<'_>]) {
        for element in elements {
            match element {
                Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                    self.tooltips(elements, placed);
                }
                Element::Tooltip { target, text, .. } => {
                    let found = placed.iter().find(|item| match target {
                        TooltipTarget::Element(name) => kind_of(item.element).1 == name,
                        TooltipTarget::Area { .. } => std::ptr::eq(item.element, element),
                    });
                    if let Some((Some(pos), Some(size))) = found.map(|i| (i.pos, i.size)) {
                        let area = self.area(pos, size);
                        self.tip(area, translate_without_catalog(text));
                    }
                }
                Element::HyperTip { target, text, .. } => {
                    let found = placed.iter().find(|item| match target {
                        TooltipTarget::Element(name) => kind_of(item.element).1 == name,
                        TooltipTarget::Area { .. } => std::ptr::eq(item.element, element),
                    });
                    if let Some((Some(pos), Some(size))) = found.map(|i| (i.pos, i.size)) {
                        let area = self.area(pos, size);
                        self.tip(area, text::plain(&translate_without_catalog(text)));
                    }
                }
                _ => {}
            }
        }
    }

    /// A texture over `to`: stretched, or with `middle` only its middle
    /// stretched and its corners as they are.
    fn picture(&mut self, name: &str, middle: Option<&str>, to: Rect) {
        let Some(texture) = self.context.texture(name).cloned() else {
            return;
        };
        let (w, h) = (texture.width() as i32, texture.height() as i32);
        let whole = Rect::new(0, 0, w, h);
        let middle = middle.and_then(|middle| sliced(middle, w, h));
        let Some(middle) = middle else {
            layer::blit(self.context.image, &texture, whole, to, [255; 4], None);
            return;
        };
        let inner = Rect {
            x0: to.x0 + middle.x0,
            y0: to.y0 + middle.y0,
            x1: to.x1 - (w - middle.x1),
            y1: to.y1 - (h - middle.y1),
        };
        let columns = |outer: Rect, inner: Rect| {
            [
                (outer.x0, inner.x0),
                (inner.x0, inner.x1),
                (inner.x1, outer.x1),
            ]
        };
        let rows = |outer: Rect, inner: Rect| {
            [
                (outer.y0, inner.y0),
                (inner.y0, inner.y1),
                (inner.y1, outer.y1),
            ]
        };
        for ((sy0, sy1), (ty0, ty1)) in rows(whole, middle).into_iter().zip(rows(to, inner)) {
            let parts = columns(whole, middle).into_iter().zip(columns(to, inner));
            for ((sx0, sx1), (tx0, tx1)) in parts {
                let source = Rect {
                    x0: sx0,
                    y0: sy0,
                    x1: sx1,
                    y1: sy1,
                };
                let target = Rect {
                    x0: tx0,
                    y0: ty0,
                    x1: tx1,
                    y1: ty1,
                };
                layer::blit(self.context.image, &texture, source, target, [255; 4], None);
            }
        }
    }

    /// One frame of a texture that has them one above another, counted
    /// from 1.
    fn frame(&mut self, name: &str, frames: u32, frame: u32, to: Rect) {
        let Some(texture) = self.context.texture(name).cloned() else {
            return;
        };
        let frames = frames.max(1);
        let (w, h) = (texture.width() as i32, (texture.height() / frames) as i32);
        let which = (frame.max(1) - 1) % frames;
        let source = Rect::new(0, which as i32 * h, w, h);
        layer::blit(self.context.image, &texture, source, to, [255; 4], None);
    }

    /// An item, written as an item string, as large as fits in `area`.
    fn item(&mut self, text: &str, area: Rect) {
        let mut words = text.split_whitespace();
        let Some(name) = words.next() else {
            return;
        };
        let mut stack = ItemStack::empty();
        stack.name = name.to_string();
        stack.count = words.next().and_then(|n| n.parse().ok()).unwrap_or(1);
        let side = area.width().min(area.height());
        let (x, y) = (
            area.x0 + (area.width() - side) / 2,
            area.y0 + (area.height() - side) / 2,
        );
        self.context.item(&stack, Rect::new(x, y, side, side));
    }

    /// How the form's text looks. Luanti's font is 16 pixels high on a slot
    /// of about 53.
    fn look(&self) -> Look {
        Look {
            color: [255; 4],
            scale: ((self.slot / 26.0).round() as u32).max(1),
            bold: false,
            italic: false,
        }
    }

    /// Writes lines of text from `at`, one under another.
    fn write(&mut self, text: &str, at: [i32; 2]) {
        let look = self.look();
        let down = (font::CELL[1] * look.scale) as i32;
        for (i, line) in rich::lines(text, look.color).iter().enumerate() {
            let at = [at[0], at[1] + i as i32 * down];
            rich::draw(self.context.image, line, at, look);
        }
    }

    /// A label without a size: each line around its height, half a slot (two
    /// fifths in the old coordinates) below the one before.
    fn label(&mut self, text: &str, pos: Pos) {
        let look = self.look();
        let half_height = (font::CELL[1] * look.scale) as i32 / 2;
        // the layout says where the row of the first line starts
        let (middle, step) = if self.real {
            (pos.y + 0.5, 0.5)
        } else {
            (pos.y + OLD_BUTTON, 15.0 / 13.0 * 0.4)
        };
        for (i, line) in rich::lines(text, look.color).iter().enumerate() {
            let at = [
                self.pixels(pos.x),
                self.pixels(middle + i as f32 * step) - half_height,
            ];
            rich::draw(self.context.image, line, at, look);
        }
    }

    /// A label with a size: its text broken to fit it.
    fn paragraph(&mut self, text: &str, area: Rect) {
        let look = self.look();
        let across = (area.width() / (font::CELL[0] * look.scale) as i32).max(1) as usize;
        let down = (font::CELL[1] * look.scale) as i32;
        let mut y = area.y0;
        for line in rich::lines(text, look.color) {
            for part in rich::wrap(&line, across) {
                if y + down > area.y1 {
                    return;
                }
                rich::draw(self.context.image, part, [area.x0, y], look);
                y += down;
            }
        }
    }

    fn list(&mut self, location: &ListLocation, name: &str, pos: Pos, size: Size, start: usize) {
        let Some(items) = (self.lists)(location, name) else {
            return;
        };
        // from one slot to the next
        let (across, down) = if self.real {
            (1.25, 1.25)
        } else {
            (1.25, 15.0 / 13.0)
        };
        let (columns, rows) = (size.w.max(0.0) as usize, size.h.max(0.0) as usize);
        let shown = items.iter().skip(start).take(columns.saturating_mul(rows));
        for (i, stack) in shown.enumerate() {
            let x = pos.x + (i % columns) as f32 * across;
            let y = pos.y + (i / columns) as f32 * down;
            let side = self.pixels(1.0);
            let rect = Rect::new(self.pixels(x), self.pixels(y), side, side);
            self.places.push(Slot {
                area: [rect.x0, rect.y0, rect.x1, rect.y1],
                location: location.clone(),
                list: name.into(),
                index: start.saturating_add(i),
            });
            self.slot(stack, rect);
        }
    }

    fn slot(&mut self, stack: &ItemStack, rect: Rect) {
        match self.slots.image.clone() {
            Some(image) => self.picture(&image, None, rect),
            None => layer::fill(self.context.image, rect, self.slots.color),
        }
        if let Some(color) = self.slots.border {
            let (x0, y0, x1, y1) = (rect.x0 - 1, rect.y0 - 1, rect.x1, rect.y1);
            for (from, to) in [
                ([x0, y0], [x1, y0]),
                ([x1, y0], [x1, y1]),
                ([x1, y1], [x0, y1]),
                ([x0, y1], [x0, y0]),
            ] {
                layer::line(self.context.image, from, to, color);
            }
        }
        if stack.is_empty() {
            return;
        }
        self.context.item(stack, rect);
        let text = said_of(stack, &mut *self.context.res.items);
        self.tip(rect, text);
    }
}

/// The top left and bottom right, in slots, of a window of `form`'s size
/// together with what `placed` shows past it.
fn extent(placed: &[Placed<'_>], form: Size) -> (Pos, Pos) {
    let mut low = Pos { x: 0.0, y: 0.0 };
    let mut high = Pos {
        x: form.w,
        y: form.h,
    };
    for item in placed {
        // a tooltip's area shows nothing until the pointer is on it
        if matches!(
            item.element,
            Element::Tooltip { .. } | Element::HyperTip { .. }
        ) {
            continue;
        }
        let area = item.clip.or_else(|| Some((item.pos?, item.size?)));
        let Some((pos, size)) = area else {
            continue;
        };
        low.x = low.x.min(pos.x).max(-REACH);
        low.y = low.y.min(pos.y).max(-REACH);
        high.x = high.x.max(pos.x + size.w).min(form.w + REACH);
        high.y = high.y.max(pos.y + size.h).min(form.h + REACH);
    }
    (low, high)
}

/// Moves everything in `placed` so that `origin` is at the top left.
fn shift(placed: &mut [Placed<'_>], origin: Pos) {
    let moved = |pos: Pos| Pos {
        x: pos.x - origin.x,
        y: pos.y - origin.y,
    };
    for item in placed {
        item.pos = item.pos.map(moved);
        item.clip = item.clip.map(|(pos, size)| (moved(pos), size));
    }
}

/// The value each scrollbar starts with, by its name.
fn scrollbars<'a>(elements: &'a [Element], found: &mut HashMap<&'a str, i32>) {
    for element in elements {
        match element {
            Element::Scrollbar { name, value, .. } => {
                found.insert(name, *value);
            }
            Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                scrollbars(elements, found);
            }
            _ => {}
        }
    }
}

/// `items` with what is in a scroll container moved as far as it is scrolled.
fn scrolled<'a>(items: &[Placed<'a>], elements: &[Element]) -> Vec<Placed<'a>> {
    let mut values = HashMap::new();
    scrollbars(elements, &mut values);
    // each container, by the part of the window it cuts to
    let mut moved = Vec::new();
    for item in items {
        if let Element::ScrollContainer {
            scrollbar,
            orientation,
            factor,
            ..
        } = item.element
            && let (Some(pos), Some(size)) = (item.pos, item.size)
        {
            let value = values.get(scrollbar.as_str()).copied().unwrap_or(0);
            let by = value as f32 * factor.unwrap_or(SCROLL_STEP);
            let by = if orientation == "horizontal" {
                Pos { x: by, y: 0.0 }
            } else {
                Pos { x: 0.0, y: by }
            };
            moved.push(((pos, size), by));
        }
    }
    items
        .iter()
        .map(|item| {
            let mut item = item.clone();
            let by = moved
                .iter()
                .find(|(clip, _)| Some(*clip) == item.clip)
                .map(|(_, by)| *by);
            if let (Some(pos), Some(by)) = (item.pos, by) {
                item.pos = Some(Pos {
                    x: pos.x - by.x,
                    y: pos.y - by.y,
                });
            }
            item
        })
        .collect()
}

/// The part of a tip's area inside `clip`, if any is.
fn within([x0, y0, x1, y1]: [i32; 4], clip: Rect) -> Option<[i32; 4]> {
    let part = [
        x0.max(clip.x0),
        y0.max(clip.y0),
        x1.min(clip.x1),
        y1.min(clip.y1),
    ];
    (part[0] < part[2] && part[1] < part[3]).then_some(part)
}

/// A box's color, which is see-through unless the text says otherwise.
fn boxed(text: &str) -> Option<Rgba> {
    let [r, g, b, a] = color::parse(text)?;
    let said = match text.strip_prefix('#') {
        Some(digits) => digits.len() == 4 || digits.len() == 8,
        None => text.contains('#'),
    };
    Some([r, g, b, if said { a } else { 0x8C }])
}

/// The middle of a nine-part picture of `w` by `h` pixels, as `x`, `x,y` or
/// `x0,y0,x1,y1`; a far side of 0 or less counts from that side.
fn sliced(text: &str, w: i32, h: i32) -> Option<Rect> {
    let numbers: Vec<i32> = text
        .split(',')
        .map(|part| part.trim().parse().ok())
        .collect::<Option<_>>()?;
    let [x0, y0, x1, y1] = match numbers[..] {
        [x] => [x, x, -x, -x],
        [x, y] => [x, y, -x, -y],
        [x0, y0, x1, y1] => [x0, y0, x1, y1],
        _ => return None,
    };
    let far = |at: i32, side: i32| if at <= 0 { side.saturating_add(at) } else { at };
    let (x1, y1) = (far(x1, w), far(y1, h));
    let fits = 0 <= x0 && x0 <= x1 && x1 <= w && 0 <= y0 && y0 <= y1 && y1 <= h;
    fits.then_some(Rect { x0, y0, x1, y1 })
}

/// An item's description, name and number.
fn said_of(stack: &ItemStack, items: &mut dyn FnMut(&str) -> Option<Item>) -> String {
    let defined = items(&stack.name).map(|item| item.definition);
    let description = scene::said(stack, "description")
        .or(defined.as_ref().map(|d| d.description.as_str()))
        .filter(|text| !text.is_empty());
    let mut lines = Vec::new();
    if let Some(description) = description {
        lines.push(translate_without_catalog(description));
    }
    lines.push(stack.name.clone());
    if stack.count > 1 {
        lines.push(format!("count {}", stack.count));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use ferris_luanti_proto::content::ItemType;
    use ferris_luanti_proto::inventory::InventoryLocation;

    use super::super::tests::item_definition;
    use super::text::{CHOSEN, LIST};
    use super::*;

    const RED: Rgba = [255, 0, 0, 255];

    const GREEN: Rgba = [0, 255, 0, 255];

    fn media(name: &str) -> Option<Vec<u8>> {
        let image = match name {
            "red.png" => Image::new(2, 2, RED),
            "green.png" => Image::new(2, 2, GREEN),
            // a red edge a pixel wide around green
            "framed.png" => {
                let mut image = Image::new(3, 3, RED);
                image.set_pixel(1, 1, GREEN);
                image
            }
            // two frames: red above green
            "strip.png" => {
                let mut image = Image::new(1, 2, RED);
                image.set_pixel(0, 1, GREEN);
                image
            }
            // a square facing the viewer
            "square.obj" => {
                return Some(
                    b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\n\
                      vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
                      vn 0 0 -1\n\
                      f 1/1/1 4/4/1 3/3/1 2/2/1\n"
                        .to_vec(),
                );
            }
            _ => return None,
        };
        Some(image.to_png())
    }

    fn items(name: &str) -> Option<Item> {
        let mut definition = item_definition(name, ItemType::Craft, "red.png");
        definition.description = "A red thing".into();
        Some(Item {
            definition: Arc::new(definition),
            node: None,
        })
    }

    /// `spec` with 20 pixels to the slot, the player holding `main`.
    fn drawn(spec: &str, main: &[ItemStack]) -> Drawn {
        let list = |at: &ListLocation, name: &str| {
            let own = matches!(
                at,
                ListLocation::Inventory(InventoryLocation::CurrentPlayer)
            );
            (own && name == "main").then_some(main)
        };
        draw(
            &Formspec::parse(spec),
            20,
            &list,
            &mut Resources {
                definition: &mut |_| None,
                items: &mut items,
                media: &mut media,
            },
        )
        .unwrap()
    }

    fn stack(count: u16) -> ItemStack {
        let mut stack = ItemStack::empty();
        stack.name = "mod:thing".into();
        stack.count = count;
        stack
    }

    #[test]
    fn the_window_is_as_large_as_the_form_says_and_colored() {
        let form = drawn("formspec_version[4]size[4,2]", &[]);
        assert_eq!((form.image.width(), form.image.height()), (80, 40));
        assert_eq!(form.image.pixel(40, 20), Some([0, 0, 0, 140]));
        let form = drawn("formspec_version[4]size[4,2]bgcolor[#00ff00]", &[]);
        assert_eq!(form.image.pixel(40, 20), Some([0, 255, 0, 255]));
    }

    #[test]
    fn what_is_placed_past_the_window_is_drawn_there() {
        // tabs sit on top of the window, 16 pixels high here
        let form = drawn(
            "formspec_version[4]size[4,2]bgcolor[#0000ffff]\
             tabheader[0,0;tabs;One,Two;1]image[4,0;1,1;red.png]",
            &[],
        );
        assert_eq!((form.image.width(), form.image.height()), (100, 56));
        let spec = Formspec::parse("formspec_version[4]size[4,2]image[4,0;1,1;red.png]");
        assert_eq!(size(&spec), Some(Size { w: 5.0, h: 2.0 }));
        assert_eq!(form.image.pixel(40, 40), Some([0, 0, 255, 255]));
        assert_eq!(form.image.pixel(90, 26), Some(RED));
        // beside the window there is nothing else
        assert_eq!(form.image.pixel(90, 50), Some([0; 4]));
        assert_ne!(form.image.pixel(2, 8), Some([0; 4]));
    }

    #[test]
    fn tabs_too_wide_for_the_form_are_written_smaller() {
        let nothing = |_: &ListLocation, _: &str| None;
        let resources = &mut Resources {
            definition: &mut |_| None,
            items: &mut items,
            media: &mut media,
        };
        // 40 pixels to the slot, so text is twice its size where it fits
        let spec =
            Formspec::parse("formspec_version[4]size[4,2]tabheader[0,0;tabs;Crafting,Recipes;1]");
        let form = draw(&spec, 40, &nothing, resources).unwrap();
        // the second tab is whole, and there is room left after it
        assert_eq!(form.image.pixel(62, 1), Some(TAB));
        assert_eq!(form.image.pixel(150, 1), Some([0; 4]));
    }

    #[test]
    fn what_is_placed_far_away_does_not_make_the_picture_huge() {
        let form = drawn("formspec_version[4]size[4,2]image[-900,0;1,1;red.png]", &[]);
        assert_eq!((form.image.width(), form.image.height()), (160, 40));
    }

    #[test]
    fn a_form_without_a_size_is_not_drawn() {
        let nothing = |_: &ListLocation, _: &str| None;
        let resources = &mut Resources {
            definition: &mut |_| None,
            items: &mut items,
            media: &mut media,
        };
        let spec = Formspec::parse("label[0,0;Hi]");
        assert!(draw(&spec, 20, &nothing, resources).is_none());
    }

    #[test]
    fn a_list_is_slots_a_quarter_apart_in_its_colors() {
        let form = drawn(
            "formspec_version[4]size[4,2]bgcolor[#000000ff]\
             listcolors[#0000ff;#00ff00;#ffffff]\
             list[current_player;main;0.5,0.5;2,1;]",
            &[ItemStack::empty(), ItemStack::empty()],
        );
        let at = |x, y| form.image.pixel(x, y).unwrap();
        let (blue, white, black) = ([0, 0, 255, 255], [255; 4], [0, 0, 0, 255]);
        // slots from 10 and from 35, each 20 across, with a border around
        assert_eq!(at(20, 20), blue);
        assert_eq!(at(45, 20), blue);
        assert_eq!(at(9, 20), white);
        assert_eq!(at(32, 20), black);
    }

    #[test]
    fn each_slot_says_where_it_is_and_which_it_is() {
        let form = drawn(
            "formspec_version[4]size[4,2]list[current_player;main;0.5,0.5;2,1;1]",
            &[stack(1), stack(2), ItemStack::empty()],
        );
        let slots: Vec<_> = form.slots.iter().map(|s| (s.area, s.index)).collect();
        assert_eq!(slots, [([10, 10, 30, 30], 1), ([35, 10, 55, 30], 2)]);
        assert_eq!(form.slots[0].list, "main");
        assert_eq!(form.window, [0, 0, 80, 40]);
    }

    #[test]
    fn what_takes_input_says_where_it_is_and_how_it_stands() {
        let form = drawn(
            "formspec_version[4]size[8,8]button[1,1;2,1;go;Go]\
             checkbox[1,3;sure;Sure;true]textlist[1,4;4,1;pick;a,b,c,d,e;5]",
            &[],
        );
        let of = |name: &'static str| form.controls.iter().filter(move |c| c.name == name);
        let button = of("go").next().unwrap();
        assert_eq!(
            (button.area, &button.kind),
            ([20, 20, 60, 40], &ControlKind::Button)
        );
        let ticked = ControlKind::Checkbox { ticked: true };
        assert_eq!(of("sure").next().unwrap().kind, ticked);
        // the chosen row is the last of those shown
        let list = of("pick").next().unwrap();
        let ControlKind::Rows { first, most } = list.kind else {
            panic!("{list:?}");
        };
        assert!(first > 0 && first == most, "{first} {most}");
        let rows = of("pick").filter(|c| matches!(c.kind, ControlKind::Row { .. }));
        assert_eq!(rows.count(), 5 - first);
    }

    #[test]
    fn items_are_shown_in_their_slots_and_say_what_they_are() {
        let held = [ItemStack::empty(), stack(3), ItemStack::empty()];
        let form = drawn(
            "formspec_version[4]size[4,2]list[current_player;main;0.5,0.5;1,1;1]",
            &held,
        );
        // the list starts at the second item
        assert_eq!(form.image.pixel(12, 12), Some(RED));
        assert_eq!(
            form.tips,
            [Tip {
                area: [10, 10, 30, 30],
                text: "A red thing\nmod:thing\ncount 3".into(),
            }]
        );
    }

    #[test]
    fn a_list_that_is_not_known_has_no_slots() {
        let form = drawn(
            "formspec_version[4]size[4,2]bgcolor[#000000ff]list[context;main;0,0;2,1;]",
            &[ItemStack::empty()],
        );
        assert_eq!(form.image.pixel(5, 5), Some([0, 0, 0, 255]));
    }

    /// A form of 4 by 2 on black, with `elements`.
    fn on_black(elements: &str) -> Drawn {
        let spec = format!("formspec_version[4]size[4,2]bgcolor[#000000ff]{elements}");
        drawn(&spec, &[])
    }

    #[test]
    fn images_are_stretched_to_their_size() {
        let form = on_black("image[1,0;2,1;red.png]animated_image[0,1;1,1;a;strip.png;2;0;2]");
        let at = |x, y| form.image.pixel(x, y).unwrap();
        assert_eq!(at(21, 1), RED);
        assert_eq!(at(58, 18), RED);
        assert_eq!(at(61, 10), [0, 0, 0, 255]);
        // the second frame of the strip
        assert_eq!(at(10, 30), GREEN);
    }

    #[test]
    fn a_nine_part_picture_keeps_its_edge_as_it_is() {
        let form = on_black("image[0,0;2,2;framed.png;1]");
        let at = |x, y| form.image.pixel(x, y).unwrap();
        assert_eq!((at(0, 0), at(0, 20), at(39, 39)), (RED, RED, RED));
        assert_eq!((at(1, 1), at(20, 20), at(38, 38)), (GREEN, GREEN, GREEN));
    }

    #[test]
    fn backgrounds_are_behind_everything_wherever_they_are_listed() {
        let form = on_black("image[0,0;1,1;red.png]background[0,0;4,2;green.png]");
        assert_eq!(form.image.pixel(10, 10), Some(RED));
        assert_eq!(form.image.pixel(50, 10), Some(GREEN));
        // filling the form, however large the element says it is
        let form = on_black("background9[0,0;0,0;framed.png;true;1]");
        assert_eq!(form.image.pixel(0, 0), Some(RED));
        assert_eq!(form.image.pixel(40, 20), Some(GREEN));
    }

    #[test]
    fn a_box_is_see_through_unless_it_says_how_solid() {
        let form = on_black("box[0,0;1,1;#ff0000]box[1,0;1,1;#ff0000ff]box[2,0;1,1;red]");
        assert_eq!(form.image.pixel(10, 10), Some([140, 0, 0, 255]));
        assert_eq!(form.image.pixel(30, 10), Some(RED));
        assert_eq!(form.image.pixel(50, 10), Some([140, 0, 0, 255]));
    }

    #[test]
    fn labels_are_written_around_their_height() {
        let form = on_black("label[0,1;II]vertlabel[3,0;II]");
        let white = |x0: u32, y0: u32, x1: u32, y1: u32| {
            (y0..y1).any(|y| (x0..x1).any(|x| form.image.pixel(x, y) == Some([255; 4])))
        };
        // across the middle of the row at 20, and nowhere far from it
        assert!(white(0, 16, 20, 24));
        assert!(!white(0, 0, 40, 14));
        assert!(!white(0, 27, 40, 40));
        // one letter under another
        assert!(white(50, 0, 70, 8));
        assert!(white(50, 9, 70, 18));
    }

    #[test]
    fn an_item_can_be_shown_on_its_own() {
        let form = on_black("item_image[1,0;1,1;mod:thing]");
        assert_eq!(form.image.pixel(30, 10), Some(RED));
    }

    #[test]
    fn slots_can_have_a_picture_behind_them() {
        let spec = "formspec_version[4]size[4,2]listimages[green.png;]\
                    list[current_player;main;0,0;1,1;]";
        let form = drawn(spec, &[ItemStack::empty()]);
        assert_eq!(form.image.pixel(10, 10), Some(GREEN));
    }

    /// The color of the middle of a button's face, over black.
    const FACE: Rgba = [61, 61, 61, 255];

    #[test]
    fn a_button_has_a_face_its_text_and_the_color_it_is_given() {
        let form = on_black(
            "button[0,0;2,1;a;I]style[b;bgcolor=#0000ff]button[2,0;2,1;b;]\
             style_type[button;bgimg=green.png]button_exit[0,1;2,1;c;]",
        );
        let at = |x, y| form.image.pixel(x, y).unwrap();
        assert_eq!(at(5, 10), FACE);
        assert!((17..24).any(|x| at(x, 10) == [255; 4]), "no text");
        assert_eq!(at(50, 10), [0, 0, 255, 255]);
        assert_eq!(at(10, 30), GREEN);
    }

    #[test]
    fn image_buttons_show_their_picture_with_a_face_unless_told_not_to() {
        let form = on_black(
            "image_button[0,0;1,1;strip.png;a;]\
             image_button[1,0;1,1;strip.png;b;;false;false]\
             item_image_button[2,0;1,1;mod:thing;c;]",
        );
        let at = |x, y| form.image.pixel(x, y).unwrap();
        // the picture fills it
        assert_eq!(at(10, 5), RED);
        assert_eq!(at(30, 5), RED);
        assert_eq!(at(50, 10), RED);
        // an item's button says what the item is
        assert_eq!(form.tips.len(), 1);
    }

    #[test]
    fn tooltips_are_for_a_named_element_or_a_part() {
        let form = on_black(
            "button[0,0;1,1;a;]tooltip[a;On the button;#000;#fff]\
             tooltip[2,0;1,1;On the part]tooltip[none;Nowhere]",
        );
        let tip = |area, text: &str| Tip {
            area,
            text: text.into(),
        };
        assert_eq!(
            form.tips,
            [
                tip([0, 0, 20, 20], "On the button"),
                tip([40, 0, 60, 20], "On the part"),
            ]
        );
    }

    /// Whether any pixel of the part is white.
    fn written(form: &Drawn, [x0, y0, x1, y1]: [u32; 4]) -> bool {
        (y0..y1).any(|y| (x0..x1).any(|x| form.image.pixel(x, y) == Some([255; 4])))
    }

    #[test]
    fn a_field_has_a_box_with_its_text_and_its_label_above() {
        let form = on_black("field[0,1;4,0.8;a;II;III]");
        assert_eq!(form.image.pixel(70, 22), Some(FIELD));
        assert!(written(&form, [0, 20, 60, 36]), "no text");
        assert!(written(&form, [0, 2, 40, 20]), "no label");
        // what is typed into a password field is not shown
        let hidden = on_black("pwdfield[0,1;4,0.8;a;]");
        assert!(!written(&hidden, [0, 20, 60, 36]));
    }

    #[test]
    fn a_checkbox_is_ticked_if_it_starts_so() {
        let (unticked, ticked) = (
            on_black("checkbox[0,1;a;;false]"),
            on_black("checkbox[0,1;a;;true]"),
        );
        assert!(!written(&unticked, [0, 0, 20, 40]));
        assert!(written(&ticked, [0, 0, 20, 40]));
    }

    #[test]
    fn a_dropdown_shows_its_choice() {
        let form = on_black("dropdown[0,0;4,1;a;II,III;2]");
        assert!(written(&form, [0, 0, 60, 20]));
        // and none, if that is the choice
        let none = on_black("dropdown[0,0;4,1;a;II,III;0]");
        assert!(!written(&none, [0, 0, 60, 20]));
    }

    #[test]
    fn a_scrollbar_has_its_handle_where_its_value_is() {
        let at = |value| {
            let form = on_black(&format!("scrollbar[0,0;4,0.5;horizontal;a;{value}]"));
            (0..80).find(|&x| form.image.pixel(x, 5) == Some(HANDLE))
        };
        assert_eq!(at(0), Some(0));
        let ranged =
            on_black("scrollbaroptions[min=10;max=20]scrollbar[0,0;4,0.5;horizontal;a;20]");
        assert_eq!(ranged.image.pixel(75, 5), Some(HANDLE));
        assert!(at(500) > Some(20));
        assert!(at(1000) > at(500));
    }

    #[test]
    fn tabs_stand_on_their_place_with_the_current_one_lit() {
        let form = on_black("tabheader[0,1;a;AAA,BBB;2]");
        let at = |x| form.image.pixel(x, 8).unwrap();
        let first = (1..80).find(|&x| at(x) == TAB).unwrap();
        let second = (1..80).find(|&x| at(x) == CURRENT_TAB).unwrap();
        assert!(first < second);
    }

    /// Whether any pixel of the part is `color`.
    fn has(form: &Drawn, [x0, y0, x1, y1]: [u32; 4], color: Rgba) -> bool {
        (y0..y1).any(|y| (x0..x1).any(|x| form.image.pixel(x, y) == Some(color)))
    }

    #[test]
    fn a_text_list_shows_its_rows_in_their_colors_with_one_chosen() {
        let form = on_black("textlist[0,0;4,2;a;II,#ff0000II,##II;2]");
        // the first row, then the second, which is the chosen one
        assert!(has(&form, [0, 0, 80, 8], [255; 4]));
        assert!(has(&form, [0, 8, 80, 16], RED));
        assert_eq!(form.image.pixel(70, 12), Some(CHOSEN));
        assert_eq!(form.image.pixel(70, 4), Some(LIST));
    }

    #[test]
    fn a_table_is_in_columns_as_it_says() {
        let form = on_black(
            "tableoptions[background=#0000ff;highlight=#00ff00]\
             tablecolumns[color;text;text]\
             table[0,0;4,2;a;#ff0000,II,III,#ffffff,I,I;2]",
        );
        // a row's color goes to the cells after it
        assert!(has(&form, [0, 0, 20, 8], RED));
        assert!(has(&form, [24, 0, 60, 8], RED));
        assert_eq!(form.image.pixel(75, 12), Some(GREEN));
        assert_eq!(form.image.pixel(75, 30), Some([0, 0, 255, 255]));
    }

    #[test]
    fn hypertext_shows_its_words_and_pictures_without_the_tags() {
        let form = on_black(
            "hypertext[0,0;4,2;a;<style color=#ff0000>II</style>\n<img name=green.png width=6 height=6>]",
        );
        assert!(has(&form, [0, 0, 12, 8], RED));
        // nothing of the tags is written after it
        assert!(!has(&form, [14, 0, 80, 8], RED));
        assert!(has(&form, [0, 8, 6, 14], GREEN));
    }

    #[test]
    fn what_is_in_a_scroll_container_is_moved_and_cut_to_it() {
        // scrolled down by 10 steps of a tenth of a slot
        let form = on_black(
            "scroll_container[0,0;2,1;bar;vertical]\
             image[0,1;1,1;red.png]image[1,0;1,1;green.png]image_button[1,1;1,1;green.png;b;]\
             tooltip[b;Moved]scroll_container_end[]\
             scrollbar[3,0;0.5,2;vertical;bar;10]",
        );
        let at = |x, y| form.image.pixel(x, y).unwrap();
        // the red has come up into view, and the first green has left
        assert_eq!(at(10, 10), RED);
        assert_eq!(at(30, 10), GREEN);
        // nothing below the container
        assert_eq!(at(10, 30), [0, 0, 0, 255]);
        assert_eq!(form.tips[0].area, [20, 0, 40, 20]);
    }

    #[test]
    fn a_model_is_shown_as_large_as_fits() {
        let form = on_black("model[0,0;2,2;m;square.obj;red.png]");
        // shaded by the side it is seen from, as in the world
        let reddish = |x, y| {
            let [r, g, b, _] = form.image.pixel(x, y).unwrap();
            r > 150 && g == 0 && b == 0
        };
        assert!(reddish(20, 20));
        // nearly to the edges
        assert!(reddish(4, 20));
        assert_eq!(form.image.pixel(60, 20), Some([0, 0, 0, 255]));
    }

    #[test]
    fn the_old_coordinates_have_their_own_spacing() {
        let form = drawn(
            "size[2,3]bgcolor[#000000ff]listcolors[#0000ff;#00ff00]\
             list[current_player;main;0,0;1,2;]",
            &[ItemStack::empty(), ItemStack::empty()],
        );
        let blue = Some([0, 0, 255, 255]);
        // the margin is 3/8 of a slot, and rows are 15/13 apart
        assert_eq!(form.image.pixel(8, 8), blue);
        assert_eq!(form.image.pixel(8, 31), blue);
        assert_eq!(form.image.pixel(8, 29), Some([0, 0, 0, 255]));
    }
}
