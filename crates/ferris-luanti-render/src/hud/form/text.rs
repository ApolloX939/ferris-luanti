//! A form's rows of text: text lists, tables and hypertext
//! (`guiTable.cpp` and `guiHyperText.cpp`).

use ferris_luanti_proto::formspec::{TableColumn, unescape};
use ferris_luanti_proto::text::translate_without_catalog;

use super::super::layer::{self, Look, Rect};
use super::super::{font, rich};
use super::Painting;
use crate::color;
use crate::image::Rgba;

/// Behind the rows, and behind the chosen one, until a form names others.
pub(super) const LIST: Rgba = [30, 30, 30, 255];
pub(super) const CHOSEN: Rgba = [70, 100, 50, 255];

/// What `tableoptions[]` say.
#[derive(Debug, Clone, Copy)]
pub(super) struct TableLook {
    background: Rgba,
    highlight: Rgba,
    color: Rgba,
}

impl Default for TableLook {
    fn default() -> Self {
        Self {
            background: LIST,
            highlight: CHOSEN,
            color: [255; 4],
        }
    }
}

impl TableLook {
    pub(super) fn say(&mut self, options: &[(String, String)]) {
        for (name, value) in options {
            let Some(color) = color::parse(value) else {
                continue;
            };
            match name.as_str() {
                "background" => self.background = color,
                "highlight" => self.highlight = color,
                "color" => self.color = color,
                _ => {}
            }
        }
    }
}

/// A row's color, if it starts with one, and what is left. `##` is a `#`.
fn row_color(row: &str) -> (Option<Rgba>, &str) {
    if row.starts_with("##") {
        return (None, &row[1..]);
    }
    if let (Some(named), Some(rest)) = (row.get(..7), row.get(7..))
        && named.starts_with('#')
        && let Some(color) = color::parse(named)
    {
        return (Some(color), rest);
    }
    (None, row)
}

/// A tag's name and its attributes, if `inside` the angle brackets is one.
fn tag(inside: &str) -> (&str, Vec<(&str, &str)>) {
    let mut words = inside.split_whitespace();
    let name = words.next().unwrap_or_default();
    let attributes = words
        .filter_map(|word| word.split_once('='))
        .map(|(name, value)| (name, value.trim_matches(['"', '\''])))
        .collect();
    (name, attributes)
}

/// One piece of hypertext.
#[derive(Debug, PartialEq)]
enum Piece {
    Words(String, Option<Rgba>),
    Break,
    /// A picture or an item, with its size if it says one.
    Picture {
        name: String,
        item: bool,
        size: Option<[i32; 2]>,
    },
}

/// The words and pictures of `markup`, without its tags.
fn pieces(markup: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut words = String::new();
    // the colors set by the tags that are open
    let mut colors: Vec<Option<Rgba>> = Vec::new();
    let mut chars = markup.chars();
    let end = |pieces: &mut Vec<Piece>, words: &mut String, colors: &[Option<Rgba>]| {
        if !words.is_empty() {
            let color = colors.iter().rev().find_map(|color| *color);
            pieces.push(Piece::Words(std::mem::take(words), color));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\\' => words.extend(chars.next()),
            '\n' => {
                end(&mut pieces, &mut words, &colors);
                pieces.push(Piece::Break);
            }
            '<' => {
                let inside: String = chars.by_ref().take_while(|&c| c != '>').collect();
                end(&mut pieces, &mut words, &colors);
                let (name, attributes) = tag(&inside);
                let said = |key| {
                    attributes
                        .iter()
                        .find(|(name, _)| *name == key)
                        .map(|&(_, value)| value)
                };
                match name {
                    "img" | "item" => {
                        let number = |key| said(key).and_then(|v| v.parse().ok());
                        let size = number("width").zip(number("height"));
                        if let Some(named) = said("name") {
                            pieces.push(Piece::Picture {
                                name: named.to_string(),
                                item: name == "item",
                                size: size.map(|(w, h)| [w, h]),
                            });
                        }
                    }
                    "global" => {}
                    _ if name.starts_with('/') => {
                        colors.pop();
                    }
                    _ => colors.push(said("color").and_then(color::parse)),
                }
            }
            c => words.push(c),
        }
    }
    end(&mut pieces, &mut words, &colors);
    pieces
}

/// The words of `markup` alone.
pub(super) fn plain(markup: &str) -> String {
    pieces(markup)
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Words(words, _) => Some(words),
            Piece::Break => Some("\n".to_string()),
            Piece::Picture { .. } => None,
        })
        .collect()
}

impl Painting<'_, '_, '_> {
    /// A line of text from `at`, no longer than `width` pixels.
    fn row(&mut self, text: &str, at: [i32; 2], width: i32, color: Rgba) {
        let look = Look {
            color,
            ..self.look()
        };
        let (cell, _) = self.cell();
        let line = rich::lines(text, color).swap_remove(0);
        let across = (width / cell).max(0) as usize;
        rich::draw(
            self.context.image,
            &line[..line.len().min(across)],
            at,
            look,
        );
    }

    /// The rows shown of a list `high` rows tall whose `chosen` one, counted
    /// from 1, is to be among them.
    fn from_row(chosen: usize, high: usize) -> usize {
        chosen.saturating_sub(high.max(1))
    }

    pub(super) fn text_list(&mut self, items: &[String], chosen: usize, area: Rect, clear: bool) {
        let (_, down) = self.cell();
        if !clear {
            layer::fill(self.context.image, area, LIST);
        }
        let high = (area.height() / down).max(0) as usize;
        let first = Self::from_row(chosen, high);
        for (i, item) in items.iter().enumerate().skip(first).take(high) {
            let y = area.y0 + (i - first) as i32 * down;
            if i + 1 == chosen {
                let row = Rect::new(area.x0, y, area.width(), down);
                layer::fill(self.context.image, row, CHOSEN);
            }
            let (color, words) = row_color(item);
            self.row(words, [area.x0, y], area.width(), color.unwrap_or([255; 4]));
        }
    }

    pub(super) fn table(
        &mut self,
        columns: &[TableColumn],
        look: TableLook,
        cells: &[String],
        chosen: usize,
        area: Rect,
    ) {
        let one = [TableColumn {
            kind: "text".to_string(),
            options: Vec::new(),
        }];
        let columns = if columns.is_empty() { &one } else { columns };
        let (cell, down) = self.cell();
        layer::fill(self.context.image, area, look.background);
        let rows: Vec<&[String]> = cells.chunks(columns.len()).collect();
        // as wide as its widest, and none for what is not shown
        let widths: Vec<i32> = columns
            .iter()
            .enumerate()
            .map(|(i, column)| match column.kind.as_str() {
                "color" => 0,
                "indent" | "tree" => 0,
                "image" => down + cell,
                _ => {
                    let widest = rows
                        .iter()
                        .filter_map(|row| row.get(i))
                        .map(|text| rich::lines(text, [255; 4])[0].len())
                        .max()
                        .unwrap_or(0);
                    (widest as i32 + 1) * cell
                }
            })
            .collect();
        let high = (area.height() / down).max(0) as usize;
        let first = Self::from_row(chosen, high);
        for (r, row) in rows.iter().enumerate().skip(first).take(high) {
            let y = area.y0 + (r - first) as i32 * down;
            if r + 1 == chosen {
                let row = Rect::new(area.x0, y, area.width(), down);
                layer::fill(self.context.image, row, look.highlight);
            }
            let mut x = area.x0;
            let mut color = look.color;
            for ((column, text), width) in columns.iter().zip(row.iter()).zip(&widths) {
                match column.kind.as_str() {
                    "color" => color = color::parse(text).unwrap_or(look.color),
                    "indent" | "tree" => {
                        x += text.parse::<i32>().unwrap_or(0).clamp(0, 64) * cell * 2;
                    }
                    "image" => {
                        // the cell's number says which of the column's pictures
                        let picture = column.options.iter().find(|(name, _)| name == text);
                        if let Some((_, name)) = picture {
                            let name = unescape(name);
                            self.picture(&name, None, Rect::new(x, y, down, down));
                        }
                        x += width;
                    }
                    _ => {
                        self.row(text, [x, y], area.x1 - x, color);
                        x += width;
                    }
                }
            }
        }
    }

    pub(super) fn hypertext(&mut self, markup: &str, area: Rect) {
        let (cell, down) = self.cell();
        let markup = translate_without_catalog(markup);
        let (mut x, mut y) = (area.x0, area.y0);
        // how tall the line being filled is
        let mut tall = down;
        for piece in pieces(&markup) {
            match piece {
                Piece::Break => {
                    (x, y, tall) = (area.x0, y + tall, down);
                }
                Piece::Words(words, color) => {
                    let look = Look {
                        color: color.unwrap_or([255; 4]),
                        ..self.look()
                    };
                    for word in words.split_inclusive(' ') {
                        let wide = word.trim_end().chars().count() as i32 * cell;
                        if x > area.x0 && x + wide > area.x1 {
                            (x, y, tall) = (area.x0, y + tall, down);
                        }
                        if y + font::CELL[1] as i32 > area.y1 {
                            return;
                        }
                        layer::text(self.context.image, word, [x, y], look);
                        x += word.chars().count() as i32 * cell;
                    }
                }
                Piece::Picture { name, item, size } => {
                    // sizes are in the game's pixels, of which a line is 16
                    let [w, h] = size.unwrap_or([down * 2; 2]);
                    if x > area.x0 && x + w > area.x1 {
                        (x, y, tall) = (area.x0, y + tall, down);
                    }
                    if y + h > area.y1 {
                        return;
                    }
                    let to = Rect::new(x, y, w, h);
                    if item {
                        self.item(&name, to);
                    } else {
                        self.picture(&name, None, to);
                    }
                    (x, tall) = (x + w, tall.max(h));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_comes_apart_into_words_and_pictures() {
        let words = |words: &str, color| Piece::Words(words.into(), color);
        let red = Some([255, 0, 0, 255]);
        assert_eq!(
            pieces("<b>a <style color=#f00>b</style></b>\\<c\n<item name=mod:x>"),
            [
                words("a ", None),
                words("b", red),
                words("<c", None),
                Piece::Break,
                Piece::Picture {
                    name: "mod:x".into(),
                    item: true,
                    size: None
                },
            ]
        );
        assert_eq!(plain("<b>a</b>\nb<img name=x.png>"), "a\nb");
    }

    #[test]
    fn a_row_may_start_with_its_color() {
        assert_eq!(row_color("#00ff00go"), (Some([0, 255, 0, 255]), "go"));
        assert_eq!(row_color("##1"), (None, "#1"));
        assert_eq!(row_color("#nope"), (None, "#nope"));
        assert_eq!(row_color("é#00ff0"), (None, "é#00ff0"));
    }
}
