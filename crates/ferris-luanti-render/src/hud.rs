//! What a player sees on top of the world: crosshair, hotbar, bars, text
//! and the other elements the server adds (`hud.cpp`).
//!
//! Pictures are stretched with the nearest pixel, as sharp as they are
//! made, where Luanti may smooth them.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ferris_luanti_proto::hud::{
    HUD_DIR_BOTTOM_TOP, HUD_DIR_RIGHT_LEFT, HUD_DIR_TOP_BOTTOM, HUD_FLAG_CHAT, HUD_FLAG_CROSSHAIR,
    HUD_FLAG_WIELDITEM, HUD_STYLE_BOLD, HUD_STYLE_ITALIC, HudElement, HudKind,
};

mod builtin;
mod font;
pub mod form;
mod items;
mod layer;
mod rich;
mod world;

use ferris_luanti_proto::content::ContentFeatures;
use ferris_luanti_proto::inventory::{Inventory, ItemStack};

use ferris_luanti_proto::wire::V3f;

use crate::camera::Camera;
use crate::image::{Image, Rgba};
use crate::picture;
use crate::scene;
use crate::scene::Item;
use crate::texture;
use items::Row;
use layer::{Look, Rect};

/// The size of a line of text: how many times larger than the font's
/// smallest, at a HUD scale of 1. Luanti's default font is 16 pixels high.
const TEXT_SCALE: f32 = 2.0;

/// `CROSSHAIR_LINE_SIZE` and `OBJECT_CROSSHAIR_LINE_SIZE`: how far from the
/// middle the crosshair's lines reach, before scaling.
const CROSSHAIR_LINE_SIZE: f32 = 10.0;
const OBJECT_CROSSHAIR_LINE_SIZE: f32 = 8.0;

/// What is on the screen besides the world.
#[derive(Debug, Clone, Copy)]
pub struct Screen<'a> {
    /// How much larger things are drawn than Luanti's `hud_scaling` of 1 on a
    /// screen of 96 dots to the inch.
    pub scale: f32,
    /// The elements the server has added, by id.
    pub elements: &'a BTreeMap<u32, HudElement>,
    /// Which of Luanti's own parts show: the `HUD_FLAG_*` bits.
    pub flags: u32,
    /// Whether what is pointed at is an object, which turns the crosshair
    /// into a cross.
    pub pointing_at_object: bool,
    /// Where the world is seen from, for waypoints and the compass.
    pub camera: Camera,
    /// Where the player is (its feet), for how far a waypoint is.
    pub position: V3f,
    /// The player's inventory, for the hotbar and inventory elements.
    pub inventory: Option<&'a Inventory>,
    /// How many slots the hotbar has.
    pub hotbar_slots: usize,
    /// The slot that is chosen, counted from 0.
    pub selected: usize,
    /// How bright the item in the player's hand is, as
    /// [`held_light`](crate::scene::held_light) gives it.
    pub held_light: [f32; 3],
    /// What is laid over the world and the held item, as
    /// [`view_tint`](crate::scene::view_tint) gives it.
    pub tint: Rgba,
    /// The lines of chat to show at the top left, oldest first, escape
    /// sequences and all.
    pub chat: &'a [&'a str],
    /// The texture behind the hotbar's slots, empty for none.
    pub hotbar_image: &'a str,
    /// The texture around the chosen slot, empty for the red frame.
    pub hotbar_selected_image: &'a str,
}

/// What drawing needs besides the screen.
pub struct Resources<'a> {
    /// The definition of a node, by content id, for the icons of items.
    pub definition: &'a mut dyn FnMut(u16) -> Option<Arc<ContentFeatures>>,
    /// What an item's name stands for.
    pub items: &'a mut dyn FnMut(&str) -> Option<Item>,
    /// The file of an image name, for textures.
    pub media: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
}

/// A picture being drawn on.
struct Context<'a, 'b> {
    image: &'a mut Image,
    screen: Screen<'b>,
    res: &'a mut Resources<'b>,
    textures: HashMap<String, Option<Image>>,
}

/// Truncates toward zero as C++ does converting a float to an integer.
fn int(v: f32) -> i32 {
    v as i32
}

/// Draws the screen's elements, and the crosshair, over `image`.
pub fn draw<'a>(image: &mut Image, screen: &Screen<'a>, resources: &mut Resources<'a>) {
    let mut context = Context {
        image,
        screen: *screen,
        res: resources,
        textures: HashMap::new(),
    };
    // the item in the hand is in front of the world and behind the rest
    if screen.flags & HUD_FLAG_WIELDITEM != 0 {
        context.held_item();
    }
    let [width, height] = context.size();
    let all = Rect::new(0, 0, width, height);
    layer::fill(context.image, all, screen.tint);
    if screen.flags & HUD_FLAG_CROSSHAIR != 0 {
        context.crosshair();
    }
    let mut elements: Vec<&HudElement> = screen.elements.values().collect();
    // lowest first; those with the same index in the order they were added
    elements.sort_by_key(|e| e.z_index);
    for element in elements {
        context.element(element);
    }
    // the chat is over everything else
    if screen.flags & HUD_FLAG_CHAT != 0 {
        context.chat();
    }
}

impl Context<'_, '_> {
    /// The item in the chosen slot, or the hand if that is empty
    /// (`Player::getWieldedItem`).
    fn held_item(&mut self) {
        let Some(inventory) = self.screen.inventory else {
            return;
        };
        let empty = ItemStack::empty();
        let in_slot = |list: &str, slot| inventory.list(list).and_then(|l| l.items.get(slot));
        let stack = in_slot("main", self.screen.selected)
            .filter(|s| !s.is_empty())
            .or_else(|| in_slot("hand", 0))
            .unwrap_or(&empty);
        let mesh = scene::of_held_item(
            stack,
            |id| (self.res.definition)(id),
            &mut *self.res.items,
            &mut *self.res.media,
            self.screen.held_light,
        );
        picture::held(self.image, &mesh, &mut *self.res.media);
    }

    fn size(&self) -> [i32; 2] {
        [self.image.width(), self.image.height()].map(|n| n as i32)
    }

    /// A texture by name, made once.
    fn texture(&mut self, name: &str) -> Option<&Image> {
        if !self.textures.contains_key(name) {
            // what the caller has comes first; hearts and the like are drawn
            // if it has none
            let made = if (self.res.media)(name).is_none() {
                builtin::picture(name)
            } else {
                None
            }
            .or_else(|| texture::make(name, &mut *self.res.media));
            self.textures.insert(name.to_string(), made);
        }
        self.textures[name].as_ref()
    }

    /// Draws a whole texture over `to`.
    fn picture(&mut self, name: &str, to: Rect) -> bool {
        self.part(name, None, to)
    }

    /// Draws a part of a texture, or all of it, over `to`.
    fn part(&mut self, name: &str, source: Option<Rect>, to: Rect) -> bool {
        let Some(texture) = self.texture(name).cloned() else {
            return false;
        };
        let whole = Rect::new(0, 0, texture.width() as i32, texture.height() as i32);
        layer::blit(
            self.image,
            &texture,
            source.unwrap_or(whole),
            to,
            [255; 4],
            None,
        );
        true
    }

    fn crosshair(&mut self) {
        let [width, height] = self.size();
        let middle = [width / 2, height / 2];
        let scale = self.screen.scale;
        let color = [255; 4];
        let name = if self.screen.pointing_at_object {
            "object_crosshair.png"
        } else {
            "crosshair.png"
        };
        // a picture only if the server or the game has one: a missing one is a
        // checker everywhere else
        let known = (self.res.media)(name).is_some();
        if let Some(texture) = self.texture(name).cloned().filter(|_| known) {
            // whole times only, as Luanti does, rounding down
            let times = scale.floor().max(1.0) as i32;
            let (w, h) = (
                texture.width() as i32 * times,
                texture.height() as i32 * times,
            );
            let to = Rect::new(middle[0] - w / 2, middle[1] - h / 2, w, h);
            let whole = Rect::new(0, 0, texture.width() as i32, texture.height() as i32);
            layer::blit(self.image, &texture, whole, to, color, None);
        } else if self.screen.pointing_at_object {
            let n = (OBJECT_CROSSHAIR_LINE_SIZE * scale).round() as i32;
            let [x, y] = middle;
            layer::line(self.image, [x - n, y - n], [x + n, y + n], color);
            layer::line(self.image, [x + n, y - n], [x - n, y + n], color);
        } else {
            let n = (CROSSHAIR_LINE_SIZE * scale).round() as i32;
            let [x, y] = middle;
            layer::line(self.image, [x - n, y], [x + n, y], color);
            layer::line(self.image, [x, y - n], [x, y + n], color);
        }
    }

    fn element(&mut self, e: &HudElement) {
        let [width, height] = self.size();
        let at = [
            (e.pos.x * width as f32 + 0.5).floor() as i32,
            (e.pos.y * height as f32 + 0.5).floor() as i32,
        ];
        match e.kind {
            HudKind::Text => self.text_element(e, at),
            HudKind::Statbar => self.statbar(e, at),
            HudKind::Image => self.image_element(e, at),
            HudKind::Waypoint => self.waypoint(e),
            HudKind::ImageWaypoint => self.image_waypoint(e),
            HudKind::Compass => self.compass(e, at),
            HudKind::Hotbar => self.hotbar(at, e.offset, e.dir, e.align),
            HudKind::Inventory => {
                let list = self.screen.inventory.and_then(|i| i.list(&e.text));
                let row = Row {
                    count: e.number as i32,
                    skip: 0,
                    list: list.map(|l| l.items.as_slice()),
                    selected: e.item as usize,
                    dir: e.dir,
                    background: &e.text2,
                };
                self.slots(at, e.offset, e.align, &row);
            }
            _ => {}
        }
    }

    fn text_element(&mut self, e: &HudElement, at: [i32; 2]) {
        let scale = self.screen.scale;
        let mut text_scale = TEXT_SCALE;
        if e.size.x > 0.0 {
            text_scale *= e.size.x;
        }
        let alpha = match (e.number >> 24) as u8 {
            // before servers set it, it was not there
            0 => 255,
            a => a,
        };
        let color = [
            (e.number >> 16) as u8,
            (e.number >> 8) as u8,
            e.number as u8,
            alpha,
        ];
        let look = Look {
            color,
            scale: (text_scale.round() as u32).max(1),
            bold: e.style & HUD_STYLE_BOLD != 0,
            italic: e.style & HUD_STYLE_ITALIC != 0,
        };
        let lines = rich::lines(&e.text, look.color);
        let line_height = font::CELL[1] as i32 * look.scale as i32;
        let total = line_height * lines.len() as i32;
        // the first line is placed by the whole text's height; the rest follow
        let mut y = at[1] + int(e.offset.y * scale) + int((e.align.y - 1.0) * (total as f32 / 2.0));
        for line in lines {
            let w = line.len() as u32 * font::CELL[0] * look.scale;
            let x = at[0] + int(e.offset.x * scale) + int((e.align.x - 1.0) * (w as f32 / 2.0));
            rich::draw(self.image, &line, [x, y], look);
            y += line_height;
        }
    }

    /// The chat, from the top left, each line broken to fit the screen
    /// (`GameUI::updateChatSize`).
    fn chat(&mut self) {
        let look = Look {
            color: [255; 4],
            scale: ((TEXT_SCALE * self.screen.scale).round() as u32).max(1),
            bold: false,
            italic: false,
        };
        let [width, _] = self.size();
        let cell = (font::CELL[0] * look.scale) as i32;
        let across = ((width - 20) / cell).max(1) as usize;
        let mut y = 5;
        // a color lasts to the end of its message
        for message in self.screen.chat {
            for line in rich::lines(message, look.color) {
                for part in rich::wrap(&line, across) {
                    rich::draw(self.image, part, [10, y], look);
                    y += (font::CELL[1] * look.scale) as i32;
                }
            }
        }
    }

    fn image_element(&mut self, e: &HudElement, at: [i32; 2]) {
        let [width, height] = self.size();
        let Some(texture) = self.texture(&e.text) else {
            return;
        };
        let (tw, th) = (texture.width() as f32, texture.height() as f32);
        let scale = self.screen.scale;
        let mut dst = [int(tw * e.scale.x * scale), int(th * e.scale.y * scale)];
        // a negative scale is a percentage of the screen
        if e.scale.x < 0.0 {
            dst[0] = (f64::from(width) * (f64::from(e.scale.x) * -0.01)) as i32;
        }
        if e.scale.y < 0.0 {
            dst[1] = (f64::from(height) * (f64::from(e.scale.y) * -0.01)) as i32;
        }
        let aligned = [
            int((e.align.x - 1.0) * dst[0] as f32 / 2.0),
            int((e.align.y - 1.0) * dst[1] as f32 / 2.0),
        ];
        let to = Rect::new(
            at[0] + aligned[0] + int(e.offset.x * scale),
            at[1] + aligned[1] + int(e.offset.y * scale),
            dst[0],
            dst[1],
        );
        self.picture(&e.text.clone(), to);
    }

    /// A row of pictures that stand for an amount (`Hud::drawStatbar`).
    fn statbar(&mut self, e: &HudElement, at: [i32; 2]) {
        let Some(texture) = self.texture(&e.text) else {
            return;
        };
        let source = [texture.width() as i32, texture.height() as i32];
        let has_background = !e.text2.is_empty() && self.texture(&e.text2).is_some();
        let scale = self.screen.scale;
        let size = if e.size.x == 0.0 && e.size.y == 0.0 {
            source.map(|n| int(n as f32 * scale))
        } else {
            [int(e.size.x * scale), int(e.size.y * scale)]
        };
        let mut p = [
            at[0] + int((e.offset.x).trunc() * scale),
            at[1] + int((e.offset.y).trunc() * scale),
        ];
        let step: [i32; 2] = match e.dir {
            HUD_DIR_RIGHT_LEFT => [-1, 0],
            HUD_DIR_TOP_BOTTOM => [0, 1],
            HUD_DIR_BOTTOM_TOP => [0, -1],
            _ => [1, 0],
        };
        // the half of a picture that is toward the way the bar goes
        let half = |of: [i32; 2], step: [i32; 2]| {
            let mut rect = Rect::new(
                0,
                0,
                of[0] - step[0].abs() * of[0] / 2,
                of[1] - step[1].abs() * of[1] / 2,
            );
            if step[0] == -1 {
                rect = rect.moved(of[0] / 2, 0);
            }
            if step[1] == -1 {
                rect = rect.moved(0, of[1] / 2);
            }
            rect
        };
        let (count, most) = (e.number as i64, e.item as i64);
        let back = [-step[0], -step[1]];
        let (source_half, dest_half) = (half(source, step), half(size, step));
        let (source_back, dest_back) = (half(source, back), half(size, back));
        let advance = [step[0] * size[0], step[1] * size[1]];
        let whole_source = Rect::new(0, 0, source[0], source[1]);
        let whole_dest = Rect::new(0, 0, size[0], size[1]);
        let (full, empty) = (e.text.clone(), e.text2.clone());
        for _ in 0..count / 2 {
            self.part(&full, Some(whole_source), whole_dest.moved(p[0], p[1]));
            p = [p[0] + advance[0], p[1] + advance[1]];
        }
        if count % 2 == 1 {
            self.part(&full, Some(source_half), dest_half.moved(p[0], p[1]));
            if has_background && most > count {
                self.part(&empty, Some(source_back), dest_back.moved(p[0], p[1]));
                p = [p[0] + advance[0], p[1] + advance[1]];
            }
        }
        if has_background && most > count {
            let start = if count % 2 == 1 {
                count / 2 + 1
            } else {
                count / 2
            };
            for _ in start..most / 2 {
                self.part(&empty, Some(whole_source), whole_dest.moved(p[0], p[1]));
                p = [p[0] + advance[0], p[1] + advance[1]];
            }
            if most % 2 == 1 {
                self.part(&empty, Some(source_half), dest_half.moved(p[0], p[1]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::hud::HUD_FLAG_HOTBAR;
    use ferris_luanti_proto::wire::V2f;

    use super::*;
    use crate::image::Rgba;

    const RED: Rgba = [255, 0, 0, 255];
    const GREEN: Rgba = [0, 255, 0, 255];
    const CLEAR: Rgba = [0, 0, 0, 0];

    fn v2(x: f32, y: f32) -> V2f {
        V2f { x, y }
    }

    fn files(name: &str) -> Option<Vec<u8>> {
        // a 2 by 2 picture of one color each, by its name
        let color = match name {
            "red.png" => RED,
            "green.png" => GREEN,
            "wide.png" => RED,
            "split.png" => {
                // red on the left, green on the right
                let mut image = Image::new(2, 1, RED);
                image.set_pixel(1, 0, GREEN);
                return Some(image.to_png());
            }
            _ => return None,
        };
        let (w, h) = if name == "wide.png" { (4, 2) } else { (2, 2) };
        Some(Image::new(w, h, color).to_png())
    }

    fn screen(elements: &BTreeMap<u32, HudElement>) -> Screen<'_> {
        Screen {
            scale: 1.0,
            elements,
            flags: 0,
            pointing_at_object: false,
            camera: Camera::at(V3f::default()),
            position: V3f::default(),
            inventory: None,
            hotbar_slots: 8,
            selected: 0,
            held_light: [1.0; 3],
            tint: [0; 4],
            chat: &[],
            hotbar_image: "",
            hotbar_selected_image: "",
        }
    }

    fn drawn(screen: &Screen<'_>, w: u32, h: u32) -> Image {
        let mut image = Image::new(w, h, CLEAR);
        draw(
            &mut image,
            screen,
            &mut Resources {
                definition: &mut |_| None,
                items: &mut |_| None,
                media: &mut files,
            },
        );
        image
    }

    fn elements(list: Vec<HudElement>) -> BTreeMap<u32, HudElement> {
        list.into_iter()
            .enumerate()
            .map(|(i, e)| (i as u32, e))
            .collect()
    }

    fn row(image: &Image, y: u32, from: u32, to: u32) -> Vec<Rgba> {
        (from..to).map(|x| image.pixel(x, y).unwrap()).collect()
    }

    #[test]
    fn the_crosshair_is_a_cross_at_the_middle_or_an_x_on_an_object() {
        let none = BTreeMap::new();
        let mut s = screen(&none);
        s.flags = HUD_FLAG_CROSSHAIR;
        let image = drawn(&s, 100, 60);
        let white = [255; 4];
        assert_eq!(image.pixel(50, 30), Some(white));
        assert_eq!(image.pixel(40, 30), Some(white));
        assert_eq!(image.pixel(60, 30), Some(white));
        assert_eq!(image.pixel(50, 20), Some(white));
        assert_eq!(image.pixel(61, 30), Some(CLEAR));
        assert_eq!(image.pixel(45, 25), Some(CLEAR));
        s.pointing_at_object = true;
        let image = drawn(&s, 100, 60);
        assert_eq!(image.pixel(42, 22), Some(white));
        assert_eq!(image.pixel(58, 22), Some(white));
        assert_eq!(image.pixel(50, 22), Some(CLEAR));
        // scaled, and gone when the server hides it
        s.pointing_at_object = false;
        s.scale = 2.0;
        assert_eq!(drawn(&s, 100, 60).pixel(70, 30), Some(white));
        s.flags = HUD_FLAG_HOTBAR;
        assert_eq!(drawn(&s, 100, 60).pixel(50, 30), Some(CLEAR));
    }

    #[test]
    fn an_image_is_placed_by_position_alignment_and_offset() {
        let map = elements(vec![HudElement {
            kind: HudKind::Image,
            text: "red.png".into(),
            pos: v2(0.5, 0.5),
            scale: v2(3.0, 2.0),
            // centered on the position, then moved
            align: v2(0.0, 0.0),
            offset: v2(10.0, -4.0),
            ..HudElement::default()
        }]);
        let image = drawn(&screen(&map), 100, 100);
        // 6 by 4 pixels, its middle at 60, 46
        assert_eq!(
            row(&image, 44, 56, 66),
            [CLEAR, RED, RED, RED, RED, RED, RED, CLEAR, CLEAR, CLEAR]
        );
        assert_eq!(image.pixel(60, 43), Some(CLEAR));
        assert_eq!(image.pixel(60, 47), Some(RED));
        assert_eq!(image.pixel(60, 48), Some(CLEAR));
    }

    #[test]
    fn a_negative_scale_is_a_part_of_the_screen() {
        let map = elements(vec![HudElement {
            kind: HudKind::Image,
            text: "red.png".into(),
            scale: v2(-10.0, -50.0),
            align: v2(1.0, 1.0),
            ..HudElement::default()
        }]);
        let image = drawn(&screen(&map), 100, 40);
        // 10 across, 20 down, from the corner
        assert_eq!(image.pixel(9, 19), Some(RED));
        assert_eq!(image.pixel(10, 5), Some(CLEAR));
        assert_eq!(image.pixel(5, 20), Some(CLEAR));
    }

    #[test]
    fn an_image_that_is_not_there_is_a_checker() {
        let map = elements(vec![HudElement {
            kind: HudKind::Image,
            text: "nothing.png".into(),
            scale: v2(1.0, 1.0),
            ..HudElement::default()
        }]);
        // as Luanti shows what it has no texture for
        assert_eq!(
            drawn(&screen(&map), 10, 10).pixel(0, 0),
            Some([255, 0, 255, 255])
        );
    }

    #[test]
    fn elements_with_a_lower_z_index_are_drawn_first() {
        let image = |name: &str, z| HudElement {
            kind: HudKind::Image,
            text: name.into(),
            scale: v2(1.0, 1.0),
            z_index: z,
            ..HudElement::default()
        };
        // added green first, but it has the higher index
        let map = elements(vec![image("green.png", 5), image("red.png", -5)]);
        assert_eq!(drawn(&screen(&map), 4, 4).pixel(0, 0), Some(GREEN));
        let map = elements(vec![image("green.png", 0), image("red.png", 0)]);
        assert_eq!(drawn(&screen(&map), 4, 4).pixel(0, 0), Some(RED));
    }

    #[test]
    fn text_has_its_color_and_is_aligned_about_its_position() {
        let text = |align: f32| HudElement {
            kind: HudKind::Text,
            text: "I".into(),
            number: 0x0000_ff00,
            pos: v2(0.5, 0.0),
            align: v2(align, 1.0),
            ..HudElement::default()
        };
        let first = |align| {
            let map = elements(vec![text(align)]);
            let image = drawn(&screen(&map), 100, 30);
            (0..100).find(|&x| (0..30).any(|y| image.pixel(x, y) == Some(GREEN)))
        };
        // left aligned starts at the position (plus the glyph's own space),
        // centered starts half a line's width before it
        let (left, center) = (first(1.0).unwrap(), first(0.0).unwrap());
        assert_eq!(left, 50 + 2);
        assert_eq!(center, 50 + 2 - 6);
        assert_eq!(first(-1.0).unwrap(), 50 + 2 - 12);
    }

    #[test]
    fn text_in_lines_goes_down_and_its_size_scales_it() {
        let map = elements(vec![HudElement {
            kind: HudKind::Text,
            text: "I\nI".into(),
            number: 0xff00_0000 | 0x00ff_0000,
            align: v2(1.0, 1.0),
            size: v2(1.0, 0.0),
            ..HudElement::default()
        }]);
        let image = drawn(&screen(&map), 40, 40);
        // two lines of 16 pixels: the second's bar is 16 pixels below
        assert_eq!(image.pixel(2, 0), Some(RED));
        assert_eq!(image.pixel(2, 16), Some(RED));
        let big = elements(vec![HudElement {
            size: v2(2.0, 0.0),
            ..map[&0].clone()
        }]);
        // twice the size: the second line is 32 pixels down
        let image = drawn(&screen(&big), 60, 80);
        assert_eq!(image.pixel(4, 32), Some(RED));
    }

    /// A statbar of two-pixel hearts on a 40 by 10 screen at the top left.
    fn bar(count: u32, most: u32, dir: u32) -> Image {
        let map = elements(vec![HudElement {
            kind: HudKind::Statbar,
            text: "red.png".into(),
            text2: "green.png".into(),
            number: count,
            item: most,
            dir,
            align: v2(0.0, 0.0),
            ..HudElement::default()
        }]);
        drawn(&screen(&map), 40, 10)
    }

    #[test]
    fn a_statbar_shows_full_halves_and_empty_hearts() {
        // 5 of 8: two whole hearts, half of one, an empty half, one empty
        let image = bar(5, 8, 0);
        assert_eq!(
            row(&image, 0, 0, 10),
            [RED, RED, RED, RED, RED, GREEN, GREEN, GREEN, CLEAR, CLEAR]
        );
        // the second of a pair of halves is the empty one's right half
        assert_eq!(image.pixel(5, 0), Some(GREEN));
        assert_eq!(image.pixel(4, 0), Some(RED));
        assert_eq!(image.pixel(8, 0), Some(CLEAR));
    }

    #[test]
    fn a_statbar_goes_the_way_it_is_told() {
        // right to left: the first picture is at the position and the next
        // one is to its left, off the screen here
        let image = bar(4, 4, HUD_DIR_RIGHT_LEFT);
        assert_eq!(image.pixel(0, 0), Some(RED));
        assert_eq!(image.pixel(2, 0), Some(CLEAR));
        let down = bar(4, 4, HUD_DIR_TOP_BOTTOM);
        assert_eq!(down.pixel(0, 0), Some(RED));
        assert_eq!(down.pixel(0, 2), Some(RED));
        assert_eq!(down.pixel(2, 0), Some(CLEAR));
    }

    #[test]
    fn a_statbar_has_the_size_it_is_given() {
        let map = elements(vec![HudElement {
            kind: HudKind::Statbar,
            text: "red.png".into(),
            number: 2,
            item: 2,
            size: v2(6.0, 4.0),
            offset: v2(3.0, 1.0),
            ..HudElement::default()
        }]);
        let image = drawn(&screen(&map), 20, 10);
        assert_eq!(
            row(&image, 1, 2, 10),
            [CLEAR, RED, RED, RED, RED, RED, RED, CLEAR]
        );
        assert_eq!(image.pixel(5, 4), Some(RED));
        assert_eq!(image.pixel(5, 5), Some(CLEAR));
    }

    // ---- slots of items ----

    use ferris_luanti_proto::content::{
        ContentFeatures, DrawType, ItemDefinition, ItemImage, ItemType, SoundSpec, TileAnimation,
        TouchInteraction,
    };
    use ferris_luanti_proto::hud::HUD_DIR_LEFT_RIGHT;
    use ferris_luanti_proto::inventory::{InventoryList, ItemStack};
    use ferris_luanti_proto::wire::Color;

    pub(super) fn item_definition(name: &str, item_type: ItemType, image: &str) -> ItemDefinition {
        let none = || ItemImage {
            name: String::new(),
            animation: TileAnimation::None,
        };
        let silent = || SoundSpec {
            name: String::new(),
            gain: 1.0,
            pitch: 1.0,
            fade: 0.0,
        };
        ItemDefinition {
            item_type,
            name: name.to_string(),
            description: String::new(),
            short_description: String::new(),
            inventory_image: ItemImage {
                name: image.to_string(),
                animation: TileAnimation::None,
            },
            wield_image: none(),
            inventory_overlay: none(),
            wield_overlay: none(),
            wield_scale: V3f {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
            stack_max: 99,
            usable: false,
            liquids_pointable: false,
            tool_capabilities: None,
            groups: BTreeMap::new(),
            node_placement_prediction: String::new(),
            sound_place: silent(),
            sound_place_failed: silent(),
            sound_use: silent(),
            sound_use_air: silent(),
            range: -1.0,
            palette_image: String::new(),
            color: Color {
                a: 255,
                r: 255,
                g: 255,
                b: 255,
            },
            place_param2: None,
            wallmounted_rotate_vertical: false,
            touch_interaction: TouchInteraction::default(),
            pointabilities: None,
            wear_bar: None,
        }
    }

    use ferris_luanti_proto::wire::V3f;

    fn lookup(name: &str) -> Option<Item> {
        let (definition, node) = match name {
            "stick" => (item_definition(name, ItemType::Craft, "red.png"), None),
            "pick" => (item_definition(name, ItemType::Tool, "green.png"), None),
            "stone" => (item_definition(name, ItemType::Node, ""), Some(1)),
            _ => return None,
        };
        Some(Item {
            definition: Arc::new(definition),
            node,
        })
    }

    fn node(content: u16) -> Option<Arc<ContentFeatures>> {
        (content == 1).then(|| {
            let mut f = ContentFeatures {
                name: "stone".into(),
                draw_type: DrawType::Normal,
                ..ContentFeatures::default()
            };
            for tile in &mut f.tiles {
                tile.name = "red.png".into();
            }
            Arc::new(f)
        })
    }

    fn air(content: u16) -> Option<Arc<ContentFeatures>> {
        (content == 0)
            .then(|| Arc::new(ContentFeatures::air()))
            .or_else(|| node(content))
    }

    fn inventory(stacks: Vec<ItemStack>) -> Inventory {
        let mut inventory = Inventory::new();
        inventory.set_list(InventoryList {
            name: "main".into(),
            width: 8,
            items: stacks,
        });
        inventory
    }

    fn hotbar() -> HudElement {
        HudElement {
            kind: HudKind::Hotbar,
            pos: v2(0.5, 1.0),
            align: v2(0.0, -1.0),
            offset: v2(0.0, -4.0),
            ..HudElement::default()
        }
    }

    fn with_items(screen: &Screen<'_>, w: u32, h: u32) -> Image {
        let mut image = Image::new(w, h, CLEAR);
        draw(
            &mut image,
            screen,
            &mut Resources {
                definition: &mut air,
                items: &mut lookup,
                media: &mut files,
            },
        );
        image
    }

    fn eight(stacks: Vec<ItemStack>) -> Inventory {
        let mut all = stacks;
        all.resize(32, ItemStack::empty());
        inventory(all)
    }

    /// How many pixels of a red picture shaded any way there are in the
    /// lower right quarter, and in all.
    fn reddish(image: &Image) -> (u32, u32) {
        let (mut lower_right, mut all) = (0, 0);
        for y in 0..image.height() {
            for x in 0..image.width() {
                if let Some([61..=255, 0, 0, 255]) = image.pixel(x, y) {
                    all += 1;
                    lower_right += u32::from(x >= image.width() / 2 && y >= image.height() / 2);
                }
            }
        }
        (lower_right, all)
    }

    #[test]
    fn the_item_in_the_chosen_slot_is_held_at_the_lower_right() {
        let none = BTreeMap::new();
        let inv = eight(vec![ItemStack::empty(), ItemStack::new("stick", 1)]);
        let mut s = screen(&none);
        s.inventory = Some(&inv);
        s.selected = 1;
        s.flags = HUD_FLAG_WIELDITEM;
        // the stick's picture is red, and shaded for the way it is turned
        let (lower_right, all) = reddish(&with_items(&s, 320, 200));
        assert!(lower_right > 200, "{lower_right}");
        assert!(lower_right * 10 > all * 7, "{lower_right} of {all}");
        // dark where the player is dark
        s.held_light = [0.0; 3];
        assert_eq!(reddish(&with_items(&s, 320, 200)), (0, 0));
        // and not shown when the server hides it
        s.held_light = [1.0; 3];
        s.flags = 0;
        assert_eq!(reddish(&with_items(&s, 320, 200)), (0, 0));
    }

    #[test]
    fn an_empty_slot_holds_the_hand() {
        let none = BTreeMap::new();
        let mut inv = eight(vec![]);
        inv.set_list(InventoryList {
            name: "hand".into(),
            width: 1,
            items: vec![ItemStack::new("stick", 1)],
        });
        let mut s = screen(&none);
        s.inventory = Some(&inv);
        s.flags = HUD_FLAG_WIELDITEM;
        let (lower_right, _) = reddish(&with_items(&s, 320, 200));
        assert!(lower_right > 200, "{lower_right}");
    }

    #[test]
    fn the_tint_lies_over_the_world_and_behind_the_hud() {
        let none = BTreeMap::new();
        let mut s = screen(&none);
        s.flags = HUD_FLAG_CROSSHAIR;
        s.tint = [0, 0, 255, 255];
        let image = drawn(&s, 100, 60);
        assert_eq!(image.pixel(0, 0), Some([0, 0, 255, 255]));
        assert_eq!(image.pixel(99, 59), Some([0, 0, 255, 255]));
        assert_eq!(image.pixel(50, 30), Some([255; 4]));
    }

    #[test]
    fn chat_is_at_the_top_left_unless_hidden() {
        let none = BTreeMap::new();
        let mut s = screen(&none);
        s.flags = HUD_FLAG_CHAT;
        // an I's top bar is its first row, from the second column
        s.chat = &["I", "\x1b(c@#ff0000)I"];
        let image = drawn(&s, 200, 100);
        assert_eq!(image.pixel(12, 5), Some([255; 4]));
        assert_eq!(image.pixel(12, 21), Some(RED));
        assert_eq!(image.pixel(10, 5), Some(CLEAR));
        // broken where the screen ends: 2 characters fit in 44 across
        s.chat = &["II II"];
        let image = drawn(&s, 44, 100);
        assert_eq!(image.pixel(12, 21), Some([255; 4]));
        s.flags = 0;
        assert_eq!(drawn(&s, 200, 100).pixel(12, 5), Some(CLEAR));
    }

    #[test]
    fn the_hotbar_is_a_row_of_slots_at_the_bottom_middle() {
        let map = elements(vec![hotbar()]);
        let inv = eight(vec![ItemStack::new("stick", 1)]);
        let mut s = screen(&map);
        s.inventory = Some(&inv);
        // none is chosen, so none has a frame
        s.selected = 99;
        let image = with_items(&s, 480, 300);
        // 8 slots of 48 with 4 around each make 448: from 16 across, the
        // first slot's picture at 20, 244
        assert_eq!(image.pixel(30, 254), Some(RED));
        assert_eq!(image.pixel(67, 291), Some(RED));
        // an empty slot is a dark backing, and the space between is bare
        assert_eq!(image.pixel(80, 254), Some(BLACK_HALF));
        assert_eq!(image.pixel(70, 254), Some(CLEAR));
        // the last slot ends at 16 + 448 - 4
        assert_eq!(image.pixel(459, 254), Some(BLACK_HALF));
        assert_eq!(image.pixel(461, 254), Some(CLEAR));
    }

    const BLACK_HALF: Rgba = [0, 0, 0, 128];

    #[test]
    fn the_chosen_slot_has_a_red_frame_or_the_servers_picture() {
        let map = elements(vec![hotbar()]);
        let inv = eight(vec![]);
        let mut s = screen(&map);
        s.inventory = Some(&inv);
        s.selected = 1;
        let image = with_items(&s, 480, 300);
        // slot 1 is at 76, 244; the frame is 4 around it
        assert_eq!(image.pixel(73, 260), Some(RED));
        assert_eq!(image.pixel(120, 241), Some(RED));
        assert_eq!(image.pixel(20, 260), Some(BLACK_HALF));
        assert_eq!(image.pixel(18, 260), Some(CLEAR));
        s.hotbar_selected_image = "green.png";
        let image = with_items(&s, 480, 300);
        // a picture 8 around the slot instead
        assert_eq!(image.pixel(69, 260), Some(GREEN));
        assert_eq!(image.pixel(73, 260), Some(GREEN));
    }

    #[test]
    fn a_hotbar_image_goes_behind_all_the_slots() {
        let map = elements(vec![hotbar()]);
        let inv = eight(vec![]);
        let mut s = screen(&map);
        s.inventory = Some(&inv);
        s.hotbar_image = "green.png";
        let image = with_items(&s, 480, 300);
        // from 2 before the first slot's frame to 2 after the last, and the
        // slots have no dark backing
        assert_eq!(image.pixel(14, 238), Some(GREEN));
        assert_eq!(image.pixel(30, 254), Some(GREEN));
        assert_eq!(image.pixel(13, 254), Some(CLEAR));
    }

    #[test]
    fn a_hotbar_too_wide_for_the_screen_is_two_rows() {
        let map = elements(vec![hotbar()]);
        let mut stacks = vec![ItemStack::empty(); 8];
        stacks[0] = ItemStack::new("stick", 1);
        stacks[4] = ItemStack::new("pick", 1);
        let inv = inventory(stacks);
        let mut s = screen(&map);
        s.inventory = Some(&inv);
        let image = with_items(&s, 300, 200);
        // four slots to a row: the upper row's first at 42, 92, the lower
        // row's first (the fifth item) at 42, 144
        assert_eq!(image.pixel(50, 100), Some(RED));
        assert_eq!(image.pixel(50, 152), Some(GREEN));
    }

    #[test]
    fn an_inventory_element_shows_a_list_in_the_direction_given() {
        let element = |dir| HudElement {
            kind: HudKind::Inventory,
            text: "main".into(),
            number: 3,
            item: 0,
            dir,
            align: v2(1.0, 1.0),
            ..HudElement::default()
        };
        let inv = eight(vec![
            ItemStack::new("stick", 1),
            ItemStack::empty(),
            ItemStack::new("pick", 1),
        ]);
        let image = |dir| {
            let map = elements(vec![element(dir)]);
            let mut s = screen(&map);
            s.inventory = Some(&inv);
            with_items(&s, 200, 200)
        };
        // left to right: the stick first
        let across = image(HUD_DIR_LEFT_RIGHT);
        assert_eq!(across.pixel(10, 10), Some(RED));
        assert_eq!(across.pixel(10 + 112, 10), Some(GREEN));
        // top to bottom
        let down = image(HUD_DIR_TOP_BOTTOM);
        assert_eq!(down.pixel(10, 10), Some(RED));
        assert_eq!(down.pixel(10, 10 + 112), Some(GREEN));
        // right to left: the stick is last
        let back = image(HUD_DIR_RIGHT_LEFT);
        assert_eq!(back.pixel(10, 10), Some(GREEN));
        assert_eq!(back.pixel(10 + 112, 10), Some(RED));
    }

    #[test]
    fn a_node_without_a_picture_is_drawn_as_a_cube() {
        let map = elements(vec![hotbar()]);
        let inv = eight(vec![ItemStack::new("stone", 1)]);
        let mut s = screen(&map);
        s.inventory = Some(&inv);
        let image = with_items(&s, 480, 300);
        // the slot's middle is the cube's red; its corner is bare backing
        assert_eq!(image.pixel(44, 268).map(|p| p[3]), Some(255));
        assert_ne!(image.pixel(44, 268), Some(BLACK_HALF));
        assert_eq!(image.pixel(21, 245), Some(BLACK_HALF));
    }

    #[test]
    fn an_item_that_is_not_known_is_an_unknown_picture() {
        let map = elements(vec![hotbar()]);
        let inv = eight(vec![ItemStack::new("mystery", 1)]);
        let mut s = screen(&map);
        s.inventory = Some(&inv);
        let image = with_items(&s, 480, 300);
        // there is no such picture, so the checker stands in
        assert_eq!(image.pixel(20, 244), Some([255, 0, 255, 255]));
    }

    #[test]
    fn a_stack_shows_its_count_and_a_tool_its_wear() {
        let map = elements(vec![hotbar()]);
        let mut worn = ItemStack::new("pick", 1);
        worn.wear = 32768;
        let inv = eight(vec![ItemStack::new("stick", 5), worn]);
        let mut s = screen(&map);
        s.inventory = Some(&inv);
        let image = with_items(&s, 480, 300);
        // a white digit in the first slot's bottom right 12 by 16
        let white = (56..68).any(|x| (276..292).any(|y| image.pixel(x, y) == Some([255; 4])));
        assert!(white);
        // the second slot has none (it is one pick), but a bar 3 high, 3 from
        // the bottom and 3 from the sides: half of it orange, half black
        assert_eq!(image.pixel(76 + 4, 244 + 48 - 5), Some([255, 201, 0, 255]));
        assert_eq!(image.pixel(76 + 44, 244 + 48 - 5), Some([0, 0, 0, 255]));
        assert_ne!(image.pixel(76 + 44, 244 + 48 - 9), Some([255; 4]));
    }

    // ---- the world's elements ----

    fn waypoint(world: V3f, item: u32) -> HudElement {
        HudElement {
            kind: HudKind::Waypoint,
            name: "I".into(),
            text: "m".into(),
            number: 0x0000_ff00,
            item,
            world_pos: world,
            align: v2(1.0, 1.0),
            ..HudElement::default()
        }
    }

    #[test]
    fn a_waypoint_is_a_name_where_the_place_is_seen() {
        let ahead = V3f {
            x: 0.0,
            y: 0.0,
            z: 10.0,
        };
        let map = elements(vec![waypoint(ahead, 1)]);
        let image = drawn(&screen(&map), 400, 200);
        // straight ahead is the middle, where the top bar of the I starts
        // two pixels in
        assert_eq!(image.pixel(202, 100), Some(GREEN));
        assert_eq!(image.pixel(200, 100), Some(CLEAR));
        // a precision of none leaves the distance out
        assert_eq!(image.pixel(202, 116), Some(CLEAR));
        // behind the eye it is not seen
        let behind = V3f {
            x: 0.0,
            y: 0.0,
            z: -10.0,
        };
        let map = elements(vec![waypoint(behind, 1)]);
        assert_eq!(drawn(&screen(&map), 400, 200), Image::new(400, 200, CLEAR));
    }

    #[test]
    fn a_waypoint_says_how_far_off_it_is() {
        let ahead = V3f {
            x: 3.0,
            y: 0.0,
            z: 4.0,
        };
        // the item is the precision plus one: 0 decimals' worth is 1
        let map = elements(vec![waypoint(ahead, 0)]);
        let image = drawn(&screen(&map), 400, 200);
        // the line below the name has the distance, "5m"
        let below = (290..360).any(|x| (116..132).any(|y| image.pixel(x, y) == Some(GREEN)));
        assert!(below);
        assert_eq!(world::distance_text(10.0, 12.345, "m"), "12.3m");
        assert_eq!(world::distance_text(1.0, 5.0, "m"), "5m");
    }

    #[test]
    fn an_image_waypoint_is_a_picture_where_the_place_is_seen() {
        let element = HudElement {
            kind: HudKind::ImageWaypoint,
            text: "red.png".into(),
            world_pos: V3f {
                x: 0.0,
                y: 0.0,
                z: 10.0,
            },
            scale: v2(2.0, 2.0),
            ..HudElement::default()
        };
        let map = elements(vec![element]);
        let image = drawn(&screen(&map), 400, 200);
        // centered on it: 4 pixels across
        assert_eq!(image.pixel(198, 98), Some(RED));
        assert_eq!(image.pixel(201, 101), Some(RED));
        assert_eq!(image.pixel(202, 100), Some(CLEAR));
    }

    fn compass(dir: u32, number: u32, size: V2f) -> HudElement {
        HudElement {
            kind: HudKind::Compass,
            text: "split.png".into(),
            dir,
            number,
            size,
            scale: v2(1.0, 1.0),
            align: v2(1.0, 1.0),
            ..HudElement::default()
        }
    }

    #[test]
    fn a_compass_can_turn_its_picture() {
        let up = |dir| {
            let map = elements(vec![compass(dir, 90, v2(8.0, 8.0))]);
            drawn(&screen(&map), 20, 20)
        };
        // turned a quarter the way that is counterclockwise, the right half
        // goes to the top and the left half to the bottom
        let turned = up(0);
        assert_eq!(turned.pixel(4, 1), Some(GREEN));
        assert_eq!(turned.pixel(4, 6), Some(RED));
        let back = up(1);
        assert_eq!(back.pixel(4, 1), Some(RED));
        assert_eq!(back.pixel(4, 6), Some(GREEN));
    }

    #[test]
    fn a_compass_can_slide_its_picture() {
        let map = elements(vec![compass(2, 180, v2(8.0, 4.0))]);
        let image = drawn(&screen(&map), 20, 20);
        // half a turn slides it half its width
        assert_eq!(
            row(&image, 0, 0, 8),
            [GREEN, GREEN, GREEN, GREEN, RED, RED, RED, RED]
        );
        assert_eq!(image.pixel(8, 0), Some(CLEAR));
        let map = elements(vec![compass(2, 0, v2(8.0, 4.0))]);
        let image = drawn(&screen(&map), 20, 20);
        assert_eq!(
            row(&image, 0, 0, 8),
            [RED, RED, RED, RED, GREEN, GREEN, GREEN, GREEN]
        );
    }

    #[test]
    fn the_compass_follows_the_way_the_camera_faces() {
        let mut s_camera = Camera::at(V3f::default());
        s_camera.yaw = 180.0;
        let map = elements(vec![compass(2, 0, v2(8.0, 4.0))]);
        let mut s = screen(&map);
        s.camera = s_camera;
        // facing the opposite way is half a turn from facing +z
        let image = drawn(&s, 20, 20);
        assert_eq!(
            row(&image, 0, 0, 8),
            [GREEN, GREEN, GREEN, GREEN, RED, RED, RED, RED]
        );
    }

    #[test]
    fn hearts_are_drawn_when_the_caller_has_no_picture() {
        let element = |text: &str| HudElement {
            kind: HudKind::Statbar,
            text: text.into(),
            number: 2,
            item: 2,
            ..HudElement::default()
        };
        let map = elements(vec![element("heart.png")]);
        let image = drawn(&screen(&map), 20, 20);
        let [r, g, _, a] = image.pixel(8, 7).unwrap();
        assert!(r > 150 && g < 80 && a == 255);
        // a file of that name is used instead
        let own = Image::new(2, 2, GREEN);
        let mut image = Image::new(20, 20, CLEAR);
        let mut media = |name: &str| (name == "heart.png").then(|| own.to_png());
        draw(
            &mut image,
            &screen(&map),
            &mut Resources {
                definition: &mut |_| None,
                items: &mut |_| None,
                media: &mut media,
            },
        );
        assert_eq!(image.pixel(0, 0), Some(GREEN));
    }
}
