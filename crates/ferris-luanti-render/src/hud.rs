//! What a player sees on top of the world: crosshair, hotbar, bars, text
//! and the other elements the server adds (`hud.cpp`).
//!
//! Pictures are stretched with the nearest pixel, as sharp as they are
//! made, where Luanti may smooth them.

use std::collections::{BTreeMap, HashMap};

use ferris_luanti_proto::hud::{
    HUD_DIR_BOTTOM_TOP, HUD_DIR_RIGHT_LEFT, HUD_DIR_TOP_BOTTOM, HUD_FLAG_CROSSHAIR, HUD_STYLE_BOLD,
    HUD_STYLE_ITALIC, HudElement, HudKind,
};

mod font;
mod layer;

use crate::image::Image;
use crate::texture;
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
}

/// What drawing needs besides the screen.
pub struct Resources<'a> {
    /// The file of an image name, for textures.
    pub media: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
}

/// A picture being drawn on.
struct Context<'a, 'b> {
    image: &'a mut Image,
    screen: Screen<'b>,
    media: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    textures: HashMap<String, Option<Image>>,
}

/// Truncates toward zero as C++ does converting a float to an integer.
fn int(v: f32) -> i32 {
    v as i32
}

/// Draws the screen's elements, and the crosshair, over `image`.
pub fn draw(image: &mut Image, screen: &Screen<'_>, resources: &mut Resources<'_>) {
    let mut context = Context {
        image,
        screen: *screen,
        media: &mut *resources.media,
        textures: HashMap::new(),
    };
    if screen.flags & HUD_FLAG_CROSSHAIR != 0 {
        context.crosshair();
    }
    let mut elements: Vec<&HudElement> = screen.elements.values().collect();
    // lowest first; those with the same index in the order they were added
    elements.sort_by_key(|e| e.z_index);
    for element in elements {
        context.element(element);
    }
}

impl Context<'_, '_> {
    fn size(&self) -> [i32; 2] {
        [self.image.width(), self.image.height()].map(|n| n as i32)
    }

    /// A texture by name, made once.
    fn texture(&mut self, name: &str) -> Option<&Image> {
        if !self.textures.contains_key(name) {
            let made = texture::make(name, self.media);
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
        let known = (self.media)(name).is_some();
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
        let lines: Vec<&str> = e.text.split('\n').collect();
        let line_height = font::CELL[1] as i32 * look.scale as i32;
        let total = line_height * lines.len() as i32;
        // the first line is placed by the whole text's height; the rest follow
        let mut y = at[1] + int(e.offset.y * scale) + int((e.align.y - 1.0) * (total as f32 / 2.0));
        for line in lines {
            let [w, _] = font::size(line, look.scale);
            let x = at[0] + int(e.offset.x * scale) + int((e.align.x - 1.0) * (w as f32 / 2.0));
            layer::text(self.image, line, [x, y], look);
            y += line_height;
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
        }
    }

    fn drawn(screen: &Screen<'_>, w: u32, h: u32) -> Image {
        let mut image = Image::new(w, h, CLEAR);
        let mut media = files;
        draw(&mut image, screen, &mut Resources { media: &mut media });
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
}
