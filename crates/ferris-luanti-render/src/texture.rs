//! Textures made from their names, as Luanti makes them: `^` lays one image
//! over another, and `[` begins a modifier (`imagesource.cpp`).

use crate::color;
use crate::image::{Image, Rgba};

/// How deep names may be nested in names.
const MAX_DEPTH: u8 = 32;

/// The widest and tallest a modifier may make an image.
const MAX_SIDE: u32 = 4096;

/// How many pixels one name may have worked on, so that no name from a server
/// takes long.
const MAX_WORK: u64 = 2 * crate::image::MAX_PIXELS;

/// Makes the texture called `name`. `media` gives the file of an image name.
///
/// An image that cannot be had is a checker, and a modifier that is not
/// understood changes nothing. `None` if there is no picture at all.
pub fn make(name: &str, media: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Option<Image> {
    Maker { media, work: 0 }.whole(name, 0)
}

/// The images Luanti's client has of its own, which servers name without
/// sending: only the empty one is asked for in practice.
fn built_in(name: &str) -> Option<Image> {
    (name == "blank.png").then(|| Image::new(1, 1, [0; 4]))
}

/// What stands in for an image there is no file of.
pub(crate) fn missing() -> Image {
    let mut image = Image::new(2, 2, [255, 0, 255, 255]);
    image.set_pixel(1, 0, [0, 0, 0, 255]);
    image.set_pixel(0, 1, [0, 0, 0, 255]);
    image
}

struct Maker<'a> {
    media: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    work: u64,
}

impl Maker<'_> {
    /// A whole name: its parts one over another, from the left.
    fn whole(&mut self, name: &str, depth: u8) -> Option<Image> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut base = None;
        for part in parts(name)? {
            if self.work > MAX_WORK {
                break;
            }
            if let Some(inner) = part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
                let top = self.whole(inner, depth + 1)?;
                match &mut base {
                    None => base = Some(top),
                    Some(base) => {
                        self.spend(&top);
                        blit(base, &top, [0, 0], [0, 0]);
                    }
                }
            } else if let Some(modifier) = part.strip_prefix('[') {
                self.modify(&mut base, modifier, depth);
            } else if !part.is_empty() {
                let top = (self.media)(part)
                    .and_then(|file| Image::from_png(&file).ok())
                    .or_else(|| built_in(part))
                    .unwrap_or_else(missing);
                self.over(&mut base, top);
            }
        }
        base
    }

    fn spend(&mut self, image: &Image) {
        self.work += u64::from(image.width()) * u64::from(image.height());
    }

    /// Lays `top` over `base`, stretching the smaller of the two to the size
    /// of the larger.
    fn over(&mut self, base: &mut Option<Image>, mut top: Image) {
        self.spend(&top);
        let Some(base) = base else {
            *base = Some(top);
            return;
        };
        match_sizes(base, &mut top);
        self.spend(base);
        blit(base, &top, [0, 0], [0, 0]);
    }

    /// Applies one modifier. One that cannot be applied changes nothing.
    fn modify(&mut self, base: &mut Option<Image>, modifier: &str, depth: u8) {
        if let Some(faces) = modifier.strip_prefix("inventorycube{") {
            self.inventory_cube(base, faces, depth);
            return;
        }
        let (kind, rest) = match modifier.find(':') {
            Some(i) => (&modifier[..i], &modifier[i + 1..]),
            None => (modifier, ""),
        };
        let args = split(rest);
        let arg = |i: usize| args.get(i).copied().unwrap_or("");
        match kind {
            "combine" => self.combine(base, &args, depth),
            "fill" => self.fill(base, &args),
            "lowpart" => self.lowpart(base, arg(0), arg(1), depth),
            _ => {
                let Some(image) = base else { return };
                self.spend(image);
                match kind {
                    "brighten" => each(image, |[r, g, b, a]| {
                        let up = |v: u8| ((255 + u16::from(v)) / 2) as u8;
                        [up(r), up(g), up(b), a]
                    }),
                    "noalpha" => each(image, |[r, g, b, _]| [r, g, b, 255]),
                    "makealpha" => {
                        let key: Vec<u8> = rest.split(',').filter_map(|v| v.parse().ok()).collect();
                        if let [r, g, b] = key[..] {
                            each(image, |c| {
                                let a = if c[..3] == [r, g, b] { 0 } else { c[3] };
                                [c[0], c[1], c[2], a]
                            });
                        }
                    }
                    "multiply" => {
                        if let Some(by) = color::parse(arg(0)) {
                            each(image, |c| {
                                let m = |i: usize| (u16::from(c[i]) * u16::from(by[i]) / 255) as u8;
                                [m(0), m(1), m(2), c[3]]
                            });
                        }
                    }
                    "screen" => {
                        if let Some(by) = color::parse(arg(0)) {
                            each(image, |c| {
                                let m = |i: usize| {
                                    let dark = u16::from(255 - c[i]) * u16::from(255 - by[i]) / 255;
                                    255 - dark as u8
                                };
                                [m(0), m(1), m(2), c[3]]
                            });
                        }
                    }
                    "colorize" => {
                        if let Some(by) = color::parse(arg(0)) {
                            colorize(image, by, arg(1));
                        }
                    }
                    "opacity" => {
                        if let Ok(ratio) = arg(0).parse::<u32>() {
                            let ratio = ratio.min(255);
                            each(image, |[r, g, b, a]| {
                                [r, g, b, (u32::from(a) * ratio / 255) as u8]
                            });
                        }
                    }
                    "invert" => {
                        let mode = arg(0);
                        let flip = ['r', 'g', 'b', 'a'].map(|c| mode.contains(c));
                        each(image, |c| {
                            std::array::from_fn(|i| if flip[i] { 255 - c[i] } else { c[i] })
                        });
                    }
                    "verticalframe" => {
                        if let (Ok(count), Ok(index)) =
                            (arg(0).parse::<u32>(), arg(1).parse::<u32>())
                        {
                            let count = count.max(1);
                            let height = (image.height() / count).max(1);
                            let top = index.min(count - 1).saturating_mul(height);
                            *image = crop(image, [0, top], [image.width(), height]);
                        }
                    }
                    "sheet" => {
                        if let (Some([w, h]), Some([x, y])) = (pair(arg(0), 'x'), pair(arg(1), ','))
                            && x >= 0
                            && y >= 0
                            && x < w
                            && y < h
                        {
                            let size = [
                                (image.width() / w as u32).max(1),
                                (image.height() / h as u32).max(1),
                            ];
                            let from = [x as u32 * size[0], y as u32 * size[1]];
                            *image = crop(image, from, size);
                        }
                    }
                    "resize" => {
                        if let Some(size) = pair(arg(0), 'x').and_then(dimensions) {
                            *image = scaled(image, size);
                            self.spend(image);
                        }
                    }
                    "mask" => {
                        if let Some(mut mask) = self.whole(&unescape(arg(0)), depth + 1) {
                            match_sizes(image, &mut mask);
                            for y in 0..image.height() {
                                for x in 0..image.width() {
                                    let (Some(c), Some(m)) = (image.pixel(x, y), mask.pixel(x, y))
                                    else {
                                        continue;
                                    };
                                    image.set_pixel(x, y, std::array::from_fn(|i| c[i] & m[i]));
                                }
                            }
                        }
                    }
                    _ => {
                        if let Some(turns) = kind.strip_prefix("transform") {
                            *image = transform(image, parse_transform(turns));
                        }
                    }
                }
            }
        }
    }

    /// `[inventorycube{top{left{right`, the picture of a node as a cube. Each
    /// face is a whole name, with `&` for `^`. It cannot go over another image.
    fn inventory_cube(&mut self, base: &mut Option<Image>, faces: &str, depth: u8) {
        if base.is_some() {
            return;
        }
        let mut names = faces.split('{').map(|name| name.replace('&', "^"));
        let mut face = || self.whole(&names.next()?, depth + 1);
        let (Some(top), Some(left), Some(right)) = (face(), face(), face()) else {
            return;
        };
        let largest = [&top, &left, &right]
            .iter()
            .map(|face| face.width().max(face.height()))
            .max()
            .unwrap_or(0);
        // as large as Luanti makes it
        let side = 9 * largest.next_power_of_two().clamp(4, 64);
        let mut cube = Image::new(side, side, [0; 4]);
        self.spend(&cube);
        for y in 0..side {
            for x in 0..side {
                let across = (x as f32 + 0.5) / side as f32;
                let down = (y as f32 + 0.5) / side as f32;
                // where in each face this is, and how much light the face gets
                let seen = [
                    (
                        &top,
                        across - 2.0 * down + 0.5,
                        across + 2.0 * down - 0.5,
                        1.0,
                    ),
                    (&left, 2.0 * across, 2.0 * down - 0.5 - across, 0.836_66),
                    (
                        &right,
                        2.0 * across - 1.0,
                        2.0 * down + across - 1.5,
                        0.670_82,
                    ),
                ];
                let within = |at: f32| (0.0..1.0).contains(&at);
                let Some((face, u, v, light)) = seen
                    .into_iter()
                    .find(|(_, u, v, _)| within(*u) && within(*v))
                else {
                    continue;
                };
                let at = |part: f32, length: u32| ((part * length as f32) as u32).min(length - 1);
                if let Some([r, g, b, a]) = face.pixel(at(u, face.width()), at(v, face.height())) {
                    let shade = |value: u8| (f32::from(value) * light) as u8;
                    cube.set_pixel(x, y, [shade(r), shade(g), shade(b), a]);
                }
            }
        }
        *base = Some(cube);
    }

    /// `[combine:WxH:X,Y=name:...`
    fn combine(&mut self, base: &mut Option<Image>, args: &[&str], depth: u8) {
        if base.is_none() {
            let size = args.first().and_then(|a| pair(a, 'x')).and_then(dimensions);
            let Some([w, h]) = size else { return };
            *base = Some(Image::new(w, h, [0; 4]));
        }
        let Some(image) = base else { return };
        self.spend(image);
        for entry in args.iter().skip(1) {
            if self.work > MAX_WORK {
                break;
            }
            let Some((at, name)) = entry.split_once('=') else {
                continue;
            };
            let Some(at) = pair(at, ',') else { continue };
            if let Some(top) = self.whole(&unescape(name), depth + 1) {
                self.spend(&top);
                blit(image, &top, at, [0, 0]);
            }
        }
    }

    /// `[fill:WxH:color` or `[fill:WxH:X,Y:color`
    fn fill(&mut self, base: &mut Option<Image>, args: &[&str]) {
        let arg = |i: usize| args.get(i).copied().unwrap_or("");
        let Some(size) = pair(arg(0), 'x').and_then(dimensions) else {
            return;
        };
        let (at, color) = match color::parse(arg(1)) {
            Some(color) => ([0, 0], color),
            None => match (pair(arg(1), ','), color::parse(arg(2))) {
                (Some(at), Some(color)) => (at, color),
                _ => return,
            },
        };
        let top = Image::new(size[0], size[1], color);
        self.spend(&top);
        match base {
            None => *base = Some(top),
            Some(base) => blit(base, &top, at, [0, 0]),
        }
    }

    /// `[lowpart:percent:name`
    fn lowpart(&mut self, base: &mut Option<Image>, percent: &str, name: &str, depth: u8) {
        let Ok(percent) = percent.parse::<u32>() else {
            return;
        };
        let percent = percent.min(100);
        let Some(top) = self.whole(&unescape(name), depth + 1) else {
            return;
        };
        self.spend(&top);
        let image = base.get_or_insert_with(|| Image::new(top.width(), top.height(), [0; 4]));
        let from = (top.height() * (100 - percent) / 100) as i32;
        blit(image, &top, [0, from], [0, from]);
    }
}

/// The parts of a name between the `^` that are in no brackets. `None` if the
/// brackets do not match.
fn parts(name: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let (mut open, mut start, mut escaped) = (0usize, 0, false);
    for (i, c) in name.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '(' => open += 1,
            ')' => open = open.checked_sub(1)?,
            '^' if open == 0 => {
                parts.push(&name[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&name[start..]);
    (open == 0).then_some(parts)
}

/// A modifier's arguments: what is between the `:` that are not escaped.
fn split(args: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut start, mut escaped) = (0, false);
    for (i, c) in args.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == ':' {
            found.push(&args[start..i]);
            start = i + 1;
        }
    }
    found.push(&args[start..]);
    found
}

/// Takes one level of escaping off.
fn unescape(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => plain.extend(chars.next()),
            _ => plain.push(c),
        }
    }
    plain
}

/// Two numbers with `between` them.
fn pair(text: &str, between: char) -> Option<[i32; 2]> {
    let (a, b) = text.split_once(between)?;
    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
}

/// A width and height a modifier may make.
fn dimensions(size: [i32; 2]) -> Option<[u32; 2]> {
    let side = |v: i32| u32::try_from(v).ok().filter(|v| (1..=MAX_SIDE).contains(v));
    Some([side(size[0])?, side(size[1])?])
}

fn each(image: &mut Image, change: impl Fn(Rgba) -> Rgba) {
    for y in 0..image.height() {
        for x in 0..image.width() {
            if let Some(c) = image.pixel(x, y) {
                image.set_pixel(x, y, change(c));
            }
        }
    }
}

/// Draws `top`, from `from` on, over `base` at `at` (`blit_with_alpha`).
fn blit(base: &mut Image, top: &Image, at: [i32; 2], from: [i32; 2]) {
    let skip = |axis: usize| from[axis].max(0).max(from[axis] - at[axis]);
    for sy in skip(1) as u32..top.height() {
        for sx in skip(0) as u32..top.width() {
            let x = i64::from(at[0]) + i64::from(sx) - i64::from(from[0]);
            let y = i64::from(at[1]) + i64::from(sy) - i64::from(from[1]);
            let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                continue;
            };
            if x >= base.width() || y >= base.height() {
                continue;
            }
            if let (Some(over), Some(under)) = (top.pixel(sx, sy), base.pixel(x, y)) {
                base.set_pixel(x, y, mixed(over, under));
            }
        }
    }
}

/// One pixel over another. Where both are partly clear this is not true alpha
/// blending; it is what Luanti does (`blit_pixel`).
fn mixed(over: Rgba, under: Rgba) -> Rgba {
    let (a, under_a) = (u32::from(over[3]), u32::from(under[3]));
    if a == 0 {
        return under;
    }
    if a == 255 || under_a == 0 {
        return over;
    }
    let mix = |i: usize| ((u32::from(under[i]) * (255 - a) + u32::from(over[i]) * a) / 255) as u8;
    let alpha = if under_a == 255 {
        255
    } else {
        under_a + (255 - under_a) * a * a / (255 * 255)
    };
    [mix(0), mix(1), mix(2), alpha as u8]
}

/// Stretches whichever has fewer pixels to the size of the other.
fn match_sizes(a: &mut Image, b: &mut Image) {
    let area = |i: &Image| u64::from(i.width()) * u64::from(i.height());
    if (a.width(), a.height()) == (b.width(), b.height()) {
    } else if area(a) < area(b) {
        *a = scaled(a, [b.width(), b.height()]);
    } else {
        *b = scaled(b, [a.width(), a.height()]);
    }
}

/// The image at another size, without smoothing.
fn scaled(image: &Image, [width, height]: [u32; 2]) -> Image {
    let mut out = Image::new(width, height, [0; 4]);
    for y in 0..height {
        for x in 0..width {
            let from = |v: u32, new: u32, old: u32| {
                (u64::from(v) * u64::from(old) / u64::from(new)) as u32
            };
            let pixel = image.pixel(
                from(x, width, image.width()),
                from(y, height, image.height()),
            );
            out.set_pixel(x, y, pixel.unwrap_or_default());
        }
    }
    out
}

/// The part of an image of `size` that starts at `from`.
pub(crate) fn crop(image: &Image, from: [u32; 2], size: [u32; 2]) -> Image {
    let mut out = Image::new(size[0], size[1], [0; 4]);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let pixel = image.pixel(from[0] + x, from[1] + y);
            out.set_pixel(x, y, pixel.unwrap_or_default());
        }
    }
    out
}

fn colorize(image: &mut Image, by: Rgba, ratio: &str) {
    let given = ratio.parse::<u32>().ok().map(|r| r.min(255));
    let keep_alpha = ratio == "alpha";
    if given == Some(255) || (given.is_none() && by[3] == 255) {
        each(image, |c| {
            if c[3] == 0 {
                return c;
            }
            let alpha = if keep_alpha {
                (u16::from(c[3]) * u16::from(by[3]) / 255) as u8
            } else {
                by[3]
            };
            [by[0], by[1], by[2], alpha]
        });
    } else {
        let part = given.unwrap_or(u32::from(by[3])) as f32 / 255.0;
        each(image, |c| {
            if c[3] == 0 {
                return c;
            }
            std::array::from_fn(|i| {
                (f32::from(c[i]) * (1.0 - part) + f32::from(by[i]) * part).round() as u8
            })
        });
    }
}

/// Which of the eight ways to turn and flip a `[transform` asks for, as 0 to 7:
/// counterclockwise quarter turns, plus 4 for a flip left to right first.
fn parse_transform(text: &str) -> u8 {
    let text = text.to_ascii_lowercase();
    let mut rest = text.as_str();
    let mut total = 0u8;
    let names = [
        ("0", 0),
        ("1", 1),
        ("2", 2),
        ("3", 3),
        ("4", 4),
        ("5", 5),
        ("6", 6),
        ("7", 7),
        ("i", 0),
        ("r90", 1),
        ("r180", 2),
        ("r270", 3),
        ("fx", 4),
        ("fy", 6),
    ];
    while let Some(&(name, next)) = names.iter().find(|(name, _)| rest.starts_with(name)) {
        rest = &rest[name.len()..];
        // the two applied one after the other
        let turns = if next < 4 {
            (next + total) % 4
        } else {
            (next + 8 - total) % 4
        };
        let flipped = (next >= 4) != (total >= 4);
        total = turns + if flipped { 4 } else { 0 };
    }
    total
}

fn transform(image: &Image, how: u8) -> Image {
    let (w, h) = (image.width(), image.height());
    let (width, height) = if how % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = Image::new(width, height, [0; 4]);
    for y in 0..height {
        for x in 0..width {
            let (from_x, from_y) = match how {
                1 => (w - 1 - y, x),
                2 => (w - 1 - x, h - 1 - y),
                3 => (y, h - 1 - x),
                4 => (w - 1 - x, y),
                5 => (y, x),
                6 => (x, h - 1 - y),
                7 => (w - 1 - y, h - 1 - x),
                _ => (x, y),
            };
            out.set_pixel(x, y, image.pixel(from_x, from_y).unwrap_or_default());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const RED: Rgba = [255, 0, 0, 255];
    const GREEN: Rgba = [0, 255, 0, 255];
    const BLUE: Rgba = [0, 0, 255, 255];
    const WHITE: Rgba = [255, 255, 255, 255];
    const CLEAR: Rgba = [0, 0, 0, 0];

    fn picture(width: u32, rows: &[Rgba]) -> Image {
        let mut image = Image::new(width, rows.len() as u32 / width, CLEAR);
        for (i, &color) in rows.iter().enumerate() {
            image.set_pixel(i as u32 % width, i as u32 / width, color);
        }
        image
    }

    /// `quad.png` is red, green / blue, white; `dot.png` is a 2 by 2 picture
    /// with only its top left, white; the others are one pixel.
    fn media(name: &str) -> Option<Vec<u8>> {
        let image = match name {
            "quad.png" => picture(2, &[RED, GREEN, BLUE, WHITE]),
            "dot.png" => picture(2, &[WHITE, CLEAR, CLEAR, CLEAR]),
            "red.png" => picture(1, &[RED]),
            "gray.png" => picture(1, &[[100, 100, 100, 255]]),
            "glass.png" => picture(1, &[[0, 0, 255, 51]]),
            "big.png" => Image::new(4, 4, GREEN),
            _ => return None,
        };
        Some(image.to_png())
    }

    fn made(name: &str) -> Image {
        make(name, &mut media).unwrap()
    }

    /// The pixels, row by row.
    fn pixels(name: &str) -> Vec<Rgba> {
        let image = made(name);
        (0..image.height())
            .flat_map(|y| (0..image.width()).map(move |x| (x, y)))
            .map(|(x, y)| image.pixel(x, y).unwrap())
            .collect()
    }

    #[test]
    fn an_inventory_cube_shows_its_top_and_two_sides() {
        let cube = made("[inventorycube{red.png{big.png{gray.png&dot.png");
        // the textures are made at least 4 pixels, and the cube 9 times that
        assert_eq!((cube.width(), cube.height()), (36, 36));
        assert_eq!(cube.pixel(18, 8), Some(RED));
        // the left side is a little darker, the right one darker still
        assert_eq!(cube.pixel(8, 22), Some([0, 213, 0, 255]));
        assert_eq!(cube.pixel(30, 27), Some([67, 67, 67, 255]));
        // around the cube there is nothing
        for corner in [(0, 0), (35, 0), (0, 35), (35, 35)] {
            assert_eq!(cube.pixel(corner.0, corner.1), Some(CLEAR));
        }
    }

    #[test]
    fn the_clients_own_blank_image_needs_no_file() {
        assert_eq!(pixels("blank.png"), [CLEAR]);
        assert_eq!(pixels("blank.png^dot.png"), [WHITE, CLEAR, CLEAR, CLEAR]);
    }

    #[test]
    fn a_plain_name_is_the_file() {
        assert_eq!(pixels("quad.png"), [RED, GREEN, BLUE, WHITE]);
        assert!(make("", &mut media).is_none());
    }

    #[test]
    fn a_missing_file_is_a_checker() {
        let (magenta, black) = ([255, 0, 255, 255], [0, 0, 0, 255]);
        assert_eq!(pixels("none.png"), [magenta, black, black, magenta]);
    }

    #[test]
    fn what_follows_is_laid_over() {
        assert_eq!(pixels("quad.png^dot.png"), [WHITE, GREEN, BLUE, WHITE]);
        // partly clear over solid mixes the two
        assert_eq!(pixels("red.png^glass.png"), [[204, 0, 51, 255]]);
    }

    #[test]
    fn the_smaller_picture_is_stretched_to_the_larger() {
        let image = made("big.png^dot.png");
        assert_eq!((image.width(), image.height()), (4, 4));
        assert_eq!(image.pixel(1, 1), Some(WHITE));
        assert_eq!(image.pixel(2, 1), Some(GREEN));
        let image = made("red.png^big.png");
        assert_eq!((image.width(), image.pixel(3, 3)), (4, Some(GREEN)));
    }

    #[test]
    fn brackets_are_made_first() {
        // the modifier applies to the dot alone, or to everything
        assert_eq!(
            pixels("quad.png^(dot.png^[multiply:#0000ff)"),
            [BLUE, GREEN, BLUE, WHITE]
        );
        assert_eq!(
            pixels("quad.png^dot.png^[multiply:#0000ff"),
            [BLUE, [0, 0, 0, 255], BLUE, BLUE]
        );
        assert!(make("red.png)", &mut media).is_none());
        assert!(make("(red.png", &mut media).is_none());
    }

    #[test]
    fn combine_places_pictures_on_a_new_one() {
        assert_eq!(
            pixels("[combine:2x2:1,0=red.png:0,1=red.png"),
            [CLEAR, RED, RED, CLEAR]
        );
        // partly outside, and an escaped separator, which layers inside
        assert_eq!(pixels("[combine:1x1:-1,-1=quad.png"), [WHITE]);
        assert_eq!(
            pixels(r"[combine:2x2:0,0=red.png\^dot.png"),
            [WHITE, RED, RED, RED]
        );
        // an escaped modifier inside
        assert_eq!(
            pixels(r"[combine:1x1:0,0=red.png\^[multiply\:#000000"),
            [[0, 0, 0, 255]]
        );
    }

    #[test]
    fn fill_makes_or_paints_a_color() {
        assert_eq!(pixels("[fill:2x1:#00ff00"), [GREEN, GREEN]);
        assert_eq!(
            pixels("quad.png^[fill:1x1:1,1:red"),
            [RED, GREEN, BLUE, RED]
        );
    }

    #[test]
    fn colors_can_be_changed() {
        let gray = [100, 100, 100, 255];
        assert_eq!(pixels("gray.png"), [gray]);
        assert_eq!(pixels("gray.png^[screen:#808080"), [[178, 178, 178, 255]]);
        assert_eq!(pixels("gray.png^[brighten"), [[177, 177, 177, 255]]);
        assert_eq!(pixels("gray.png^[invert:rg"), [[155, 155, 100, 255]]);
        assert_eq!(pixels("gray.png^[opacity:127"), [[100, 100, 100, 127]]);
        assert_eq!(pixels("glass.png^[noalpha"), [BLUE]);
        assert_eq!(
            pixels("quad.png^[makealpha:255,0,0"),
            [[255, 0, 0, 0], GREEN, BLUE, WHITE]
        );
    }

    #[test]
    fn colorize_takes_a_ratio_or_the_colors_alpha() {
        let all = "gray.png^[colorize:#ff0000";
        assert_eq!(pixels(all), [RED]);
        assert_eq!(pixels(&format!("{all}:51")), [[131, 80, 80, 255]]);
        assert_eq!(pixels("gray.png^[colorize:#ff000033"), [[131, 80, 80, 214]]);
        assert_eq!(pixels("glass.png^[colorize:red:alpha"), [[255, 0, 0, 51]]);
        // a clear pixel stays clear
        assert_eq!(pixels("dot.png^[colorize:red")[1], CLEAR);
    }

    #[test]
    fn pictures_can_be_turned_and_flipped() {
        for (name, expected) in [
            ("R90", [GREEN, WHITE, RED, BLUE]),
            ("R180", [WHITE, BLUE, GREEN, RED]),
            ("R270", [BLUE, RED, WHITE, GREEN]),
            ("FX", [GREEN, RED, WHITE, BLUE]),
            ("5", [RED, BLUE, GREEN, WHITE]),
            ("FY", [BLUE, WHITE, RED, GREEN]),
            ("7", [WHITE, GREEN, BLUE, RED]),
            ("FXFY", [WHITE, BLUE, GREEN, RED]),
        ] {
            assert_eq!(
                pixels(&format!("quad.png^[transform{name}")),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn pictures_can_be_cut_and_resized() {
        assert_eq!(pixels("quad.png^[verticalframe:2:1"), [BLUE, WHITE]);
        assert_eq!(pixels("quad.png^[sheet:2x2:1,0"), [GREEN]);
        assert_eq!(pixels("quad.png^[resize:1x1"), [RED]);
        assert_eq!(pixels("quad.png^[resize:4x1"), [RED, RED, GREEN, GREEN]);
        // the lower half of one over another
        let image = made("big.png^[lowpart:50:red.png^[resize:4x4");
        assert_eq!((image.width(), image.height()), (4, 4));
        assert_eq!(
            pixels("[fill:2x2:#00ff00^[lowpart:50:quad.png"),
            [GREEN, GREEN, BLUE, WHITE]
        );
    }

    #[test]
    fn a_mask_keeps_the_bits_both_have() {
        assert_eq!(pixels("quad.png^[mask:dot.png"), [RED, CLEAR, CLEAR, CLEAR]);
    }

    #[test]
    fn what_is_not_understood_changes_nothing() {
        assert_eq!(pixels("red.png^[sparkle:9"), [RED]);
        assert_eq!(pixels("red.png^[resize:what"), [RED]);
        assert_eq!(pixels("red.png^[verticalframe:0:5"), [RED]);
        assert!(make("[multiply:#ffffff", &mut media).is_none());
    }

    #[test]
    fn a_name_cannot_ask_for_too_much() {
        assert!(make("[combine:100000x100000", &mut media).is_none());
        assert_eq!(pixels("red.png^[resize:100000x100000"), [RED]);
        let deep = format!("{}red.png{}", "(".repeat(5000), ")".repeat(5000));
        assert!(make(&deep, &mut media).is_none());
        let many = format!("[fill:4000x4000:red{}", "^[fill:4000x4000:red".repeat(500));
        let started = std::time::Instant::now();
        let image = make(&many, &mut media).unwrap();
        assert_eq!(image.width(), 4000);
        assert!(started.elapsed().as_secs() < 20);
    }
}
