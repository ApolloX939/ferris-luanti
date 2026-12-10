//! A form, such as the inventory screen, as Luanti draws it
//! (`guiFormSpecMenu.cpp` and `guiInventoryList.cpp`).
//!
//! Where things go is worked out by [`Formspec::layout`], in units of an
//! inventory slot; here they are drawn with so many pixels to the slot.

use std::collections::{BTreeMap, HashMap};

use ferris_luanti_proto::formspec::{Element, Formspec, ListLocation, Placed};
use ferris_luanti_proto::hud::HudElement;
use ferris_luanti_proto::inventory::ItemStack;
use ferris_luanti_proto::text::translate_without_catalog;
use ferris_luanti_proto::wire::V3f;

use super::layer::{self, Rect};
use super::{Context, Resources, Screen};
use crate::camera::Camera;
use crate::color;
use crate::image::{Image, Rgba};
use crate::scene::{self, Item};

/// The widest and tallest a form is drawn, in pixels.
const MAX_SIDE: f32 = 4096.0;

/// Luanti's own colors, until a form names others.
const BACKGROUND: Rgba = [0, 0, 0, 140];
const FULL_SCREEN: Rgba = [0, 0, 0, 180];
const SLOT: Rgba = [128, 128, 128, 255];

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
#[derive(Debug, Clone, Copy)]
struct Slots {
    color: Rgba,
    border: Option<Rgba>,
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
    tips: Vec<Tip>,
}

/// Draws `spec` with `slot` pixels to the side of an inventory slot. `lists`
/// gives the items of an inventory's list, if it is known. `None` if the form
/// does not say how large it is.
pub fn draw<'r, 'i>(
    spec: &Formspec,
    slot: u32,
    lists: &dyn Fn(&ListLocation, &str) -> Option<&'i [ItemStack]>,
    resources: &mut Resources<'r>,
) -> Option<Drawn> {
    let layout = spec.layout();
    let size = layout.size?;
    let slot = slot.max(1) as f32;
    let side = |units: f32| (units * slot).round().clamp(1.0, MAX_SIDE) as u32;
    let mut image = Image::new(side(size.w), side(size.h), [0; 4]);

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
        let all = Rect::new(0, 0, image.width() as i32, image.height() as i32);
        layer::fill(&mut image, all, background);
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
        },
        tips: Vec::new(),
    };
    // list colors have no place, so they are not in the layout
    for element in &spec.elements {
        painting.settings(element);
    }
    for item in &layout.items {
        painting.element(item);
    }
    let tips = painting.tips;
    Some(Drawn {
        image,
        behind: screen.then_some(full_screen),
        tips,
    })
}

impl Painting<'_, '_, '_> {
    fn pixels(&self, units: f32) -> i32 {
        (units * self.slot).round() as i32
    }

    /// Takes in what changes how things look and has no place itself.
    fn settings(&mut self, element: &Element) {
        if let Element::ListColors { slot, border, .. } = element {
            self.slots.color = color::parse(slot).unwrap_or(self.slots.color);
            self.slots.border = border.as_deref().and_then(color::parse);
        }
    }

    fn element(&mut self, item: &Placed<'_>) {
        if let (
            Element::List {
                location,
                name,
                size,
                start,
                ..
            },
            Some(pos),
        ) = (item.element, item.pos)
        {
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
            for (i, stack) in items
                .iter()
                .skip(*start)
                .take(columns.saturating_mul(rows))
                .enumerate()
            {
                let x = pos.x + (i % columns) as f32 * across;
                let y = pos.y + (i / columns) as f32 * down;
                let side = self.pixels(1.0);
                let rect = Rect::new(self.pixels(x), self.pixels(y), side, side);
                self.slot(stack, rect);
            }
        }
    }

    fn slot(&mut self, stack: &ItemStack, rect: Rect) {
        layer::fill(self.context.image, rect, self.slots.color);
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
        self.tips.push(Tip {
            area: [rect.x0, rect.y0, rect.x1, rect.y1],
            text,
        });
    }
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
    use super::*;

    const RED: Rgba = [255, 0, 0, 255];

    fn media(name: &str) -> Option<Vec<u8>> {
        (name == "red.png").then(|| Image::new(2, 2, RED).to_png())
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
