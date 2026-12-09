//! Drawing flat shapes, pictures and text on a picture.

use super::font;
use crate::image::{Image, Rgba};

/// A rectangle of pixels: from `[x0, y0]` up to but not including `[x1, y1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub(super) fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x0: x,
            y0: y,
            x1: x + width,
            y1: y + height,
        }
    }

    pub(super) fn width(self) -> i32 {
        self.x1 - self.x0
    }

    pub(super) fn height(self) -> i32 {
        self.y1 - self.y0
    }

    /// The part of this inside `other`.
    pub(super) fn clipped(self, other: Self) -> Self {
        Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    pub(super) fn moved(self, dx: i32, dy: i32) -> Self {
        Self {
            x0: self.x0 + dx,
            y0: self.y0 + dy,
            x1: self.x1 + dx,
            y1: self.y1 + dy,
        }
    }
}

/// Lays `color`, which may be see-through, over the pixel at `x`, `y`.
pub(super) fn plot(image: &mut Image, x: i32, y: i32, color: Rgba) {
    let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
        return;
    };
    let Some(under) = image.pixel(x, y) else {
        return;
    };
    let a = u32::from(color[3]);
    let out = match a {
        255 => color,
        0 => return,
        _ => {
            let (ua, rest) = (u32::from(under[3]), 255 - a);
            // the alpha the two make together, and the colors weighted by it
            let alpha = a + ua * rest / 255;
            let mix = |i: usize| {
                let weighted = u32::from(color[i]) * a * 255 + u32::from(under[i]) * ua * rest;
                (weighted / (alpha * 255).max(1)) as u8
            };
            [mix(0), mix(1), mix(2), alpha as u8]
        }
    };
    image.set_pixel(x, y, out);
}

/// Fills a rectangle.
pub(super) fn fill(image: &mut Image, rect: Rect, color: Rgba) {
    for y in rect.y0..rect.y1 {
        for x in rect.x0..rect.x1 {
            plot(image, x, y, color);
        }
    }
}

/// A line, a pixel thick, from one point to another and including both.
pub(super) fn line(image: &mut Image, from: [i32; 2], to: [i32; 2], color: Rgba) {
    let (dx, dy) = ((to[0] - from[0]).abs(), (to[1] - from[1]).abs());
    let steps = dx.max(dy);
    for i in 0..=steps {
        let t = if steps == 0 {
            0.0
        } else {
            i as f32 / steps as f32
        };
        let at = |a: i32, b: i32| (a as f32 + (b - a) as f32 * t).round() as i32;
        plot(image, at(from[0], to[0]), at(from[1], to[1]), color);
    }
}

/// Draws the part `source` of a picture over `to`, stretched to fit and
/// multiplied by `tint`, only inside `clip`.
pub(super) fn blit(
    image: &mut Image,
    picture: &Image,
    source: Rect,
    to: Rect,
    tint: Rgba,
    clip: Option<Rect>,
) {
    if to.width() <= 0 || to.height() <= 0 || source.width() <= 0 || source.height() <= 0 {
        return;
    }
    let visible = clip.map_or(to, |c| to.clipped(c));
    for y in visible.y0..visible.y1 {
        for x in visible.x0..visible.x1 {
            // the middle of the pixel, as a part of the way across
            let across = (f64::from(x - to.x0) + 0.5) / f64::from(to.width());
            let down = (f64::from(y - to.y0) + 0.5) / f64::from(to.height());
            let sx = f64::from(source.x0) + across * f64::from(source.width());
            let sy = f64::from(source.y0) + down * f64::from(source.height());
            let Some(texel) = picture.pixel(sx as u32, sy as u32) else {
                continue;
            };
            let part = |i: usize| (u32::from(texel[i]) * u32::from(tint[i]) / 255) as u8;
            plot(image, x, y, [part(0), part(1), part(2), part(3)]);
        }
    }
}

/// How a line of text looks.
#[derive(Debug, Clone, Copy)]
pub(super) struct Look {
    pub color: Rgba,
    /// How many times larger than the smallest size.
    pub scale: u32,
    pub bold: bool,
    pub italic: bool,
}

/// Draws a line of text with its top left at `at`, and says how wide it is.
pub(super) fn text(image: &mut Image, line: &str, at: [i32; 2], look: Look) -> u32 {
    let scale = look.scale.max(1) as i32;
    for (i, c) in line.chars().enumerate() {
        let left = at[0] + i as i32 * font::CELL[0] as i32 * scale;
        for (row, bits) in font::glyph(c).iter().enumerate() {
            // an italic leans: the higher a row, the farther right
            let lean = if look.italic {
                (6 - row as i32) * scale / 3
            } else {
                0
            };
            for column in 0..5 {
                if bits >> (4 - column) & 1 == 0 {
                    continue;
                }
                let x = left + column * scale + lean;
                let y = at[1] + row as i32 * scale;
                let width = scale + i32::from(look.bold);
                fill(image, Rect::new(x, y, width, scale), look.color);
            }
        }
    }
    font::size(line, look.scale.max(1))[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = [255, 0, 0, 255];
    const CLEAR: Rgba = [0, 0, 0, 0];

    fn blank(w: u32, h: u32) -> Image {
        Image::new(w, h, CLEAR)
    }

    fn look(scale: u32) -> Look {
        Look {
            color: RED,
            scale,
            bold: false,
            italic: false,
        }
    }

    #[test]
    fn a_rectangle_is_filled_and_stays_inside_the_picture() {
        let mut image = blank(4, 4);
        fill(&mut image, Rect::new(-2, 1, 4, 2), RED);
        assert_eq!(image.pixel(1, 1), Some(RED));
        assert_eq!(image.pixel(2, 1), Some(CLEAR));
        assert_eq!(image.pixel(0, 3), Some(CLEAR));
        // right off the picture is harmless
        fill(&mut image, Rect::new(10, 10, 5, 5), RED);
    }

    #[test]
    fn a_see_through_color_mixes_with_what_is_under_it() {
        let mut image = Image::new(1, 1, [0, 0, 255, 255]);
        plot(&mut image, 0, 0, [255, 0, 0, 128]);
        let [r, _, b, a] = image.pixel(0, 0).unwrap();
        assert_eq!(a, 255);
        assert!(
            (127..=129).contains(&r) && (126..=128).contains(&b),
            "{r} {b}"
        );
        // over nothing it keeps its own color and alpha
        let mut image = blank(1, 1);
        plot(&mut image, 0, 0, [255, 0, 0, 128]);
        assert_eq!(image.pixel(0, 0), Some([255, 0, 0, 128]));
    }

    #[test]
    fn a_line_reaches_both_ends() {
        let mut image = blank(5, 5);
        line(&mut image, [0, 0], [4, 4], RED);
        assert_eq!(image.pixel(0, 0), Some(RED));
        assert_eq!(image.pixel(2, 2), Some(RED));
        assert_eq!(image.pixel(4, 4), Some(RED));
        assert_eq!(image.pixel(4, 0), Some(CLEAR));
    }

    #[test]
    fn a_picture_is_stretched_over_its_place_and_tinted() {
        let mut picture = blank(2, 1);
        picture.set_pixel(0, 0, [255, 255, 255, 255]);
        picture.set_pixel(1, 0, [0, 255, 0, 255]);
        let mut image = blank(8, 4);
        let all = Rect::new(0, 0, 2, 1);
        blit(&mut image, &picture, all, Rect::new(2, 1, 4, 2), RED, None);
        // the left half is white times red, the right green times red
        assert_eq!(image.pixel(2, 1), Some([255, 0, 0, 255]));
        assert_eq!(image.pixel(3, 2), Some([255, 0, 0, 255]));
        assert_eq!(image.pixel(4, 1), Some([0, 0, 0, 255]));
        assert_eq!(image.pixel(1, 1), Some(CLEAR));
        assert_eq!(image.pixel(6, 1), Some(CLEAR));
    }

    #[test]
    fn a_picture_is_cut_off_by_its_clip() {
        let picture = Image::new(1, 1, RED);
        let mut image = blank(4, 1);
        let all = Rect::new(0, 0, 1, 1);
        let clip = Rect::new(1, 0, 2, 1);
        blit(
            &mut image,
            &picture,
            all,
            Rect::new(0, 0, 4, 1),
            [255; 4],
            Some(clip),
        );
        let row: Vec<_> = (0..4).map(|x| image.pixel(x, 0).unwrap()).collect();
        assert_eq!(row, [CLEAR, RED, RED, CLEAR]);
    }

    #[test]
    fn a_part_of_a_picture_can_be_the_source() {
        let mut picture = blank(2, 1);
        picture.set_pixel(1, 0, RED);
        let mut image = blank(2, 1);
        blit(
            &mut image,
            &picture,
            Rect::new(1, 0, 1, 1),
            Rect::new(0, 0, 2, 1),
            [255; 4],
            None,
        );
        assert_eq!(image.pixel(0, 0), Some(RED));
        assert_eq!(image.pixel(1, 0), Some(RED));
    }

    #[test]
    fn text_draws_its_glyphs_at_the_size_asked() {
        let mut image = blank(20, 20);
        let width = text(&mut image, "I", [1, 2], look(2));
        assert_eq!(width, 12);
        // the I's top bar is its first row (0x0E: columns 1 to 3), doubled
        assert_eq!(image.pixel(1 + 2, 2), Some(RED));
        assert_eq!(image.pixel(1 + 6, 3), Some(RED));
        assert_eq!(image.pixel(1, 2), Some(CLEAR));
        assert_eq!(image.pixel(1 + 8, 2), Some(CLEAR));
        // its stem runs down the middle (column 2)
        assert_eq!(image.pixel(1 + 4, 2 + 2 * 4), Some(RED));
    }

    #[test]
    fn bold_text_is_a_pixel_wider_and_italic_leans() {
        let mut plain = blank(8, 8);
        text(&mut plain, "I", [0, 0], look(1));
        let mut bold = blank(8, 8);
        text(
            &mut bold,
            "I",
            [0, 0],
            Look {
                bold: true,
                ..look(1)
            },
        );
        // the bar's right end is at column 3, and bold adds column 4
        assert_eq!(plain.pixel(4, 0), Some(CLEAR));
        assert_eq!(bold.pixel(4, 0), Some(RED));
        let mut italic = blank(24, 24);
        text(
            &mut italic,
            "I",
            [0, 0],
            Look {
                italic: true,
                ..look(3)
            },
        );
        let mut upright = blank(24, 24);
        text(&mut upright, "I", [0, 0], look(3));
        // the top row has moved right, the bottom has not
        let first = |image: &Image, y: u32| (0..24).find(|&x| image.pixel(x, y) != Some(CLEAR));
        assert!(first(&italic, 0) > first(&upright, 0));
        assert_eq!(first(&italic, 18), first(&upright, 18));
    }
}
