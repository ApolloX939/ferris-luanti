//! Text with colors in it, as Luanti's escape sequences give them
//! (`EnrichedString`).

use ferris_luanti_proto::text::translate_without_catalog;

use super::font;
use super::layer::{self, Look};
use crate::color;
use crate::image::{Image, Rgba};

/// A character and its color.
pub(super) type Letter = (char, Rgba);

/// The lines of `text` as they are shown: translations put together, escape
/// sequences gone, and each character with the color in force, `plain` until
/// the text names one.
pub(super) fn lines(text: &str, plain: Rgba) -> Vec<Vec<Letter>> {
    let text = translate_without_catalog(text);
    let mut lines = vec![Vec::new()];
    let mut color = plain;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\n' => lines.push(Vec::new()),
            '\x1b' => {
                // `ESC x` drops x too
                if chars.next() != Some('(') {
                    continue;
                }
                let mut inside = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        ')' => break,
                        '\\' => inside.extend(chars.next()),
                        c => inside.push(c),
                    }
                }
                // other kinds, such as a background, are passed over
                if let Some(named) = inside.strip_prefix("c@") {
                    color = color::parse(named).unwrap_or(color);
                }
            }
            c => {
                if let Some(line) = lines.last_mut() {
                    line.push((c, color));
                }
            }
        }
    }
    lines
}

/// `line` in pieces of at most `across` characters, broken at spaces where
/// there are any.
pub(super) fn wrap(mut line: &[Letter], across: usize) -> Vec<&[Letter]> {
    let mut parts = Vec::new();
    while line.len() > across {
        // the space broken at is shown on neither side
        let (end, next) = match line[..=across].iter().rposition(|(c, _)| *c == ' ') {
            Some(space) if space > 0 => (space, space + 1),
            _ => (across, across),
        };
        parts.push(&line[..end]);
        line = &line[next..];
    }
    parts.push(line);
    parts
}

/// Draws a line with its first character's top left at `at`, in the shape
/// `look` gives and the colors of its letters.
pub(super) fn draw(image: &mut Image, line: &[Letter], at: [i32; 2], look: Look) {
    let mut x = at[0];
    for run in line.chunk_by(|a, b| a.1 == b.1) {
        let text: String = run.iter().map(|(c, _)| c).collect();
        let color = run.first().map_or(look.color, |(_, color)| *color);
        layer::text(image, &text, [x, at[1]], Look { color, ..look });
        x += (run.len() as u32 * font::CELL[0] * look.scale.max(1)) as i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgba = [255; 4];
    const RED: Rgba = [255, 0, 0, 255];

    fn text(line: &[Letter]) -> String {
        line.iter().map(|(c, _)| c).collect()
    }

    #[test]
    fn colors_are_taken_from_the_text() {
        // what core.colorize makes, on two lines
        let said = lines("a \x1b(c@#ff0000)b\nc\x1b(c@#ffffff)d\x1b(b@#000)", WHITE);
        let colored: Vec<Vec<Letter>> = vec![
            vec![('a', WHITE), (' ', WHITE), ('b', RED)],
            vec![('c', RED), ('d', WHITE)],
        ];
        assert_eq!(said, colored);
    }

    #[test]
    fn translated_text_is_put_together() {
        let said = lines("\x1b(T@mod)Hello \x1bFyou\x1bE!\x1bE", WHITE);
        assert_eq!(text(&said[0]), "Hello you!");
    }

    #[test]
    fn long_lines_break_at_spaces_or_else_anywhere() {
        let broken = |s: &str| -> Vec<String> {
            let line = &lines(s, WHITE)[0];
            wrap(line, 5).iter().map(|part| text(part)).collect()
        };
        assert_eq!(broken("ab cd ef"), ["ab cd", "ef"]);
        assert_eq!(broken("abcdefg h"), ["abcde", "fg h"]);
        assert_eq!(broken("short"), ["short"]);
    }
}
