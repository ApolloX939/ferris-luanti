//! Pictures for what Luanti's own client has files for and servers do not
//! send: hearts and bubbles. They are drawn here as plain shapes, used only
//! when the caller's media has no file of that name.

use crate::image::{Image, Rgba};

/// The rows of a heart, one character a pixel: `#` the edge, `o` the fill,
/// `*` a shine.
const HEART: [&str; 7] = [
    ".##..##.", "#o*##oo#", "#oooooo#", "#oooooo#", ".#oooo#.", "..#oo#..", "...##...",
];

/// A picture of 16 by 16 pixels from rows of 8 by 7, each pixel drawn twice
/// as wide and high.
fn drawn(rows: &[&str; 7], color: impl Fn(char) -> Option<Rgba>) -> Image {
    let mut image = Image::new(16, 16, [0; 4]);
    for (y, row) in rows.iter().enumerate() {
        for (x, c) in row.chars().enumerate() {
            let Some(color) = color(c) else {
                continue;
            };
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                image.set_pixel(x as u32 * 2 + dx, y as u32 * 2 + 1 + dy, color);
            }
        }
    }
    image
}

/// A circle outline with a shine, as a bubble.
fn bubble(edge: Rgba, fill: Rgba, shine: Rgba) -> Image {
    let mut image = Image::new(16, 16, [0; 4]);
    for y in 0..16u32 {
        for x in 0..16u32 {
            let (dx, dy) = (x as f32 + 0.5 - 8.0, y as f32 + 0.5 - 8.0);
            let radius = (dx * dx + dy * dy).sqrt();
            if radius <= 7.0 {
                image.set_pixel(x, y, if radius > 5.5 { edge } else { fill });
            }
        }
    }
    for (x, y) in [(5, 4), (6, 4), (5, 5)] {
        image.set_pixel(x, y, shine);
    }
    image
}

/// The picture called `name`, if it is one of these.
pub(super) fn picture(name: &str) -> Option<Image> {
    Some(match name {
        "heart.png" => drawn(&HEART, |c| match c {
            '#' => Some([110, 0, 0, 255]),
            'o' => Some([220, 30, 30, 255]),
            '*' => Some([255, 160, 160, 255]),
            _ => None,
        }),
        "heart_gone.png" => drawn(&HEART, |c| match c {
            '#' => Some([40, 40, 40, 255]),
            'o' => Some([70, 70, 70, 160]),
            '*' => Some([100, 100, 100, 160]),
            _ => None,
        }),
        "bubble.png" => bubble(
            [60, 110, 220, 255],
            [120, 170, 255, 120],
            [255, 255, 255, 255],
        ),
        "bubble_gone.png" => bubble([60, 60, 80, 160], [0, 0, 0, 0], [60, 60, 80, 160]),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hearts_and_bubbles_are_16_pixels() {
        for name in [
            "heart.png",
            "heart_gone.png",
            "bubble.png",
            "bubble_gone.png",
        ] {
            let image = picture(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!((image.width(), image.height()), (16, 16), "{name}");
        }
        assert!(picture("stone.png").is_none());
    }

    #[test]
    fn a_heart_is_red_and_a_gone_heart_is_gray() {
        let middle = |name| picture(name).unwrap().pixel(8, 7).unwrap();
        let [r, g, b, a] = middle("heart.png");
        assert!(r > 150 && g < 80 && b < 80 && a == 255);
        let [r, g, b, _] = middle("heart_gone.png");
        assert!(r == g && g == b);
        // the corner of the picture is bare
        assert_eq!(picture("heart.png").unwrap().pixel(0, 0), Some([0; 4]));
    }

    #[test]
    fn a_bubble_is_round_and_blue() {
        let bubble = picture("bubble.png").unwrap();
        assert_eq!(bubble.pixel(0, 0), Some([0; 4]));
        let [r, _, b, _] = bubble.pixel(8, 1).unwrap();
        assert!(b > r);
    }
}
