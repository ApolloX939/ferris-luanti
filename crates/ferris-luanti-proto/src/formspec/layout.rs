//! Where a formspec's elements are.
//!
//! The unit is the side of an inventory slot, which is what "real
//! coordinates" count in. Elements of the old coordinate system are converted
//! with the rules of Luanti's `GUIFormSpecMenu` (verified against 5.18.0),
//! containers are added in, and nothing depends on the screen or on fonts:
//! where Luanti would measure text, the size is not known and left out.
//!
//! Not taken into account: `style[]` (which can resize inventory slots), how
//! far a scroll container is scrolled, and a `real_coordinates[]` in the
//! middle of a form (the form's own setting is used for all of it, prepend
//! included).

use super::{Element, FieldKind, Formspec, Pos, Size, TooltipTarget};

/// A form's elements and where they are.
///
/// Not taken into account: `style[]` (which can resize inventory slots), how
/// far a scroll container is scrolled, and a `real_coordinates[]` in the
/// middle of a form (the form's own setting is used for all of it, prepend
/// included).
#[derive(Debug, Clone, PartialEq)]
pub struct Layout<'a> {
    /// The size of the form, `None` without `size[]`.
    pub size: Option<Size>,
    /// The elements that have a place, in the order they are drawn. Containers
    /// are not listed; their contents are, with the offset added.
    pub items: Vec<Placed<'a>>,
}

/// One element and where it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed<'a> {
    /// The element.
    pub element: &'a Element,
    /// Its top left corner. (For a checkbox, `y` is its middle, as its
    /// height depends on the font.) `None` if it depends on the screen.
    pub pos: Option<Pos>,
    /// Its size, `None` if it depends on a font.
    pub size: Option<Size>,
    /// The visible area of the scroll container it is in, if any.
    pub clip: Option<(Pos, Size)>,
}

/// How far apart old coordinates are, in slots (`spacing` over `imgsize`).
const SPACING_X: f32 = 5.0 / 4.0;
const SPACING_Y: f32 = 15.0 / 13.0;
/// The old system's margin inside the form.
const PADDING: f32 = 3.0 / 8.0;
/// Half the height of a button or field in the old system.
const BUTTON: f32 = SPACING_Y * 0.35;

fn at(x: f32, y: f32) -> Option<Pos> {
    Some(Pos { x, y })
}

fn area(w: f32, h: f32) -> Option<Size> {
    Some(Size { w, h })
}

/// Where an element is, before it is put in a [`Placed`].
type Spot = (Option<Pos>, Option<Size>);

struct Walk<'a> {
    real: bool,
    form: Option<Size>,
    items: Vec<Placed<'a>>,
}

impl<'a> Walk<'a> {
    fn width(&self) -> Option<f32> {
        self.form.map(|s| s.w)
    }

    /// Places `elements` whose container offsets add up to `offset`.
    fn walk(&mut self, elements: &'a [Element], offset: Pos, clip: Option<(Pos, Size)>) {
        for element in elements {
            match element {
                Element::Container { pos, elements } => {
                    let inner = Pos {
                        x: offset.x + pos.x,
                        y: offset.y + pos.y,
                    };
                    self.walk(elements, inner, clip);
                }
                // always in real coordinates, and its contents count from it
                Element::ScrollContainer {
                    pos,
                    size,
                    elements,
                    ..
                } => {
                    let pos = Pos {
                        x: offset.x + pos.x,
                        y: offset.y + pos.y,
                    };
                    self.items.push(Placed {
                        element,
                        pos: Some(pos),
                        size: Some(*size),
                        clip,
                    });
                    self.walk(elements, pos, Some((pos, *size)));
                }
                _ => {
                    let spot = if self.real {
                        self.real(element, offset)
                    } else {
                        self.old(element, offset)
                    };
                    if let Some((pos, size)) = spot {
                        self.items.push(Placed {
                            element,
                            pos,
                            size,
                            clip,
                        });
                    }
                }
            }
        }
    }

    /// An element in real coordinates; `None` if it has no place.
    fn real(&self, element: &Element, offset: Pos) -> Option<Spot> {
        let moved = |p: &Pos| Pos {
            x: offset.x + p.x,
            y: offset.y + p.y,
        };
        let sized = |p: &Pos, s: &Size| (Some(moved(p)), Some(*s));
        Some(match element {
            Element::Image { pos, size, .. } => (Some(moved(pos)), *size),
            Element::ItemImage { pos, size, .. }
            | Element::Button { pos, size, .. }
            | Element::ImageButton { pos, size, .. }
            | Element::ItemImageButton { pos, size, .. }
            | Element::ButtonKey { pos, size, .. }
            | Element::Scrollbar { pos, size, .. }
            | Element::TextList { pos, size, .. }
            | Element::Table { pos, size, .. }
            | Element::Box { pos, size, .. }
            | Element::Hypertext { pos, size, .. }
            | Element::AnimatedImage { pos, size, .. }
            | Element::Model { pos, size, .. } => sized(pos, size),
            Element::Field { pos, size, .. } => (pos.as_ref().map(moved), *size),
            // a height left out counts as 1
            Element::Dropdown { pos, size, .. } => {
                let h = if size.h == 0.0 { 1.0 } else { size.h };
                (Some(moved(pos)), area(size.w, h))
            }
            // placed by the middle of its first line
            Element::Label { pos, size, .. } => match size {
                Some(size) => sized(pos, size),
                None => {
                    let p = moved(pos);
                    (at(p.x, p.y - 0.5), None)
                }
            },
            // placed by its middle across
            Element::VertLabel { pos, .. } => {
                let p = moved(pos);
                (at(p.x - 0.5, p.y), None)
            }
            Element::Checkbox { pos, .. } => (Some(moved(pos)), None),
            // stands on its position
            Element::TabHeader {
                pos, width, height, ..
            } => {
                let p = moved(pos);
                let h = height.unwrap_or(2.0 * BUTTON);
                let size = width.or(self.width()).map(|w| Size { w, h });
                (at(p.x, p.y - h), size)
            }
            // slots, a quarter of a slot apart
            Element::List { pos, size, .. } => (
                Some(moved(pos)),
                area(
                    size.w + (size.w - 1.0) * 0.25,
                    size.h + (size.h - 1.0) * 0.25,
                ),
            ),
            // filling the form, and past each edge by what the position says
            Element::Background {
                pos,
                auto_clip: true,
                ..
            } => (
                at(-pos.x, -pos.y),
                self.form
                    .and_then(|f| area(f.w + 2.0 * pos.x, f.h + 2.0 * pos.y)),
            ),
            Element::Background { pos, size, .. } => sized(pos, size),
            Element::Tooltip { target, .. } | Element::HyperTip { target, .. } => match target {
                TooltipTarget::Area { pos, size } => sized(pos, size),
                TooltipTarget::Element(_) => return None,
            },
            _ => return None,
        })
    }

    /// An element in the old coordinate system, converted.
    fn old(&self, element: &Element, offset: Pos) -> Option<Spot> {
        let base = |p: &Pos| Pos {
            x: PADDING + (offset.x + p.x) * SPACING_X,
            y: PADDING + (offset.y + p.y) * SPACING_Y,
        };
        // as wide as that many cells, without the gap after the last
        let narrow = |w: f32| w * SPACING_X - (SPACING_X - 1.0);
        let short = |h: f32| h - (SPACING_Y - 1.0);
        let cells = |p: &Pos, s: &Size| (Some(base(p)), area(s.w * SPACING_X, s.h * SPACING_Y));
        let slots = |p: &Pos, s: &Size| (Some(base(p)), Some(*s));
        // buttons are one height, centered on the height asked for
        let button = |p: &Pos, s: &Size| {
            let b = base(p);
            (
                at(b.x, b.y + s.h / 2.0 - BUTTON),
                area(narrow(s.w), 2.0 * BUTTON),
            )
        };
        let icon = |p: &Pos, s: &Size| {
            (
                Some(base(p)),
                area(narrow(s.w), s.h * SPACING_Y - (SPACING_Y - 1.0)),
            )
        };
        Some(match element {
            Element::Image { pos, size, .. } => (Some(base(pos)), *size),
            Element::ItemImage { pos, size, .. }
            | Element::AnimatedImage { pos, size, .. }
            | Element::Model { pos, size, .. } => slots(pos, size),
            Element::Scrollbar { pos, size, .. }
            | Element::TextList { pos, size, .. }
            | Element::Table { pos, size, .. }
            | Element::Box { pos, size, .. } => cells(pos, size),
            Element::Button { pos, size, .. } | Element::ButtonKey { pos, size, .. } => {
                button(pos, size)
            }
            Element::ImageButton { pos, size, .. } | Element::ItemImageButton { pos, size, .. } => {
                icon(pos, size)
            }
            Element::Field {
                pos: Some(pos),
                size: Some(size),
                kind,
                ..
            } => {
                let b = base(pos);
                let (x, y) = (b.x - PADDING, b.y - PADDING);
                if *kind == FieldKind::TextArea {
                    (at(x, y + BUTTON), area(narrow(size.w), short(size.h)))
                } else {
                    (
                        at(x, y + size.h / 2.0 - BUTTON),
                        area(narrow(size.w), 2.0 * BUTTON),
                    )
                }
            }
            Element::Field { .. } => (None, None),
            Element::Hypertext { pos, size, .. } => {
                let b = base(pos);
                (
                    at(b.x - PADDING, b.y - PADDING + BUTTON),
                    area(narrow(size.w), short(size.h)),
                )
            }
            Element::Dropdown { pos, size, .. } => {
                (Some(base(pos)), area(size.w * SPACING_Y, 2.0 * BUTTON))
            }
            Element::Label { pos, .. } => (
                at(
                    PADDING + (offset.x + pos.x) * SPACING_X,
                    PADDING + (offset.y + pos.y + 7.0 / 30.0) * SPACING_Y - BUTTON,
                ),
                None,
            ),
            Element::VertLabel { pos, .. } => {
                let b = base(pos);
                (at(b.x, b.y + 0.5 - BUTTON), None)
            }
            Element::Checkbox { pos, .. } => {
                let b = base(pos);
                (at(b.x, b.y + 0.5), None)
            }
            // no margin for these
            Element::TabHeader { pos, .. } => (
                at(
                    (offset.x + pos.x) * SPACING_X,
                    (offset.y + pos.y) * SPACING_Y - 2.0 * BUTTON,
                ),
                self.width().and_then(|w| area(w, 2.0 * BUTTON)),
            ),
            // slots as far apart as everything else
            Element::List { pos, size, .. } => (
                Some(base(pos)),
                area(
                    (size.w - 1.0) * SPACING_X + 1.0,
                    (size.h - 1.0) * SPACING_Y + 1.0,
                ),
            ),
            // its offsets are in screen pixels here
            Element::Background {
                auto_clip: true, ..
            } => (None, None),
            Element::Background { pos, size, .. } => {
                let b = base(pos);
                (
                    at(b.x - (SPACING_X - 1.0) / 2.0, b.y - (SPACING_Y - 1.0) / 2.0),
                    area(size.w * SPACING_X, size.h * SPACING_Y),
                )
            }
            Element::Tooltip { target, .. } | Element::HyperTip { target, .. } => match target {
                TooltipTarget::Area { pos, size } => cells(pos, size),
                TooltipTarget::Element(_) => return None,
            },
            _ => return None,
        })
    }
}

impl Formspec {
    /// Works out where the elements are. See [`Layout`] and [`Placed`] for what is known and what is not.
    pub fn layout(&self) -> Layout<'_> {
        let real = self.uses_real_coordinates();
        let size = self.size.map(|(s, _)| {
            if real {
                s
            } else {
                Size {
                    w: 2.0 * PADDING + SPACING_X * (s.w - 1.0) + 1.0,
                    h: 2.0 * PADDING + SPACING_Y * (s.h - 1.0) + 1.0 + BUTTON * 2.0 / 3.0,
                }
            }
        });
        let mut walk = Walk {
            real,
            form: size,
            items: Vec::new(),
        };
        walk.walk(&self.elements, Pos::default(), None);
        Layout {
            size,
            items: walk.items,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SX: f32 = 5.0 / 4.0;
    const SY: f32 = 15.0 / 13.0;
    const PAD: f32 = 3.0 / 8.0;
    const BTN: f32 = SY * 0.35;

    /// `(x, y, w, h)` of everything placed, with -1 for what is not known.
    fn boxes(spec: &Formspec) -> Vec<[f32; 4]> {
        spec.layout()
            .items
            .iter()
            .map(|p| {
                let pos = p.pos.map_or((-1.0, -1.0), |p| (p.x, p.y));
                let size = p.size.map_or((-1.0, -1.0), |s| (s.w, s.h));
                [pos.0, pos.1, size.0, size.1]
            })
            .collect()
    }

    fn close(got: &[[f32; 4]], expected: &[[f32; 4]]) {
        assert_eq!(got.len(), expected.len(), "{got:?}");
        for (i, (g, e)) in got.iter().zip(expected).enumerate() {
            let same = g.iter().zip(e).all(|(a, b)| (a - b).abs() < 1e-4);
            assert!(same, "item {i}: {g:?} is not {e:?}");
        }
    }

    #[test]
    fn real_coordinates_are_kept_and_containers_added_in() {
        let spec = Formspec::parse(
            "formspec_version[4]size[10,8]\
             container[1,2]button[1,1;3,0.8;a;A]container[0.5,0]box[0,0;1,1;#000]container_end[]container_end[]\
             list[current_player;main;0,0;8,4;]dropdown[1,1;3;d;a;1]label[2,3;Hi]\
             label[2,3;4,1;Hi]checkbox[1,1;c;C]vertlabel[2,1;v]\
             tabheader[0,2;t;a,b;1]tabheader[0,2;0.5;u;a,b;1;false;true]\
             tabheader[0,2;4,0.5;w;a,b;1;false;true]field[n;L;d]",
        );
        let layout = spec.layout();
        assert_eq!(layout.size, Some(Size { w: 10.0, h: 8.0 }));
        let tab = 2.0 * BTN;
        close(
            &boxes(&spec),
            &[
                [2.0, 3.0, 3.0, 0.8],
                [1.5, 2.0, 1.0, 1.0],
                // slots a quarter apart
                [0.0, 0.0, 9.75, 4.75],
                [1.0, 1.0, 3.0, 1.0],
                // a label is placed by its middle; its width is the text's
                [2.0, 2.5, -1.0, -1.0],
                [2.0, 3.0, 4.0, 1.0],
                [1.0, 1.0, -1.0, -1.0],
                [1.5, 1.0, -1.0, -1.0],
                // tabs stand on their position and are as wide as the form
                [0.0, 2.0 - tab, 10.0, tab],
                [0.0, 1.5, 10.0, 0.5],
                [0.0, 1.5, 4.0, 0.5],
                // the old field without a place depends on the screen
                [-1.0, -1.0, -1.0, -1.0],
            ],
        );
    }

    #[test]
    fn old_coordinates_are_converted() {
        let spec = Formspec::parse(
            "size[8,9]button[1,2;3,1;a;A]image[1,2;3,1;x.png]box[1,2;3,1;#000]\
             image_button[1,2;3,1;x.png;b;B]field[1,2;3,1;f;F;]textarea[1,2;3,2;t;T;]\
             list[current_player;main;1,2;8,4;]dropdown[1,2;3;d;a;1]\
             background[1,2;3,1;bg.png]label[1,2;L]checkbox[1,2;c;C]\
             tabheader[1,2;h;a;1]container[1,1]image[0,1;1,1;x.png]container_end[]",
        );
        let layout = spec.layout();
        let size = layout.size.unwrap();
        assert!((size.w - (2.0 * PAD + SX * 7.0 + 1.0)).abs() < 1e-4);
        assert!((size.h - (2.0 * PAD + SY * 8.0 + 1.0 + BTN * 2.0 / 3.0)).abs() < 1e-4);
        let (x, y) = (PAD + SX, PAD + 2.0 * SY);
        let narrow = 3.0 * SX - (SX - 1.0);
        close(
            &boxes(&spec),
            &[
                [x, y + 0.5 - BTN, narrow, 2.0 * BTN],
                [x, y, 3.0, 1.0],
                [x, y, 3.0 * SX, SY],
                [x, y, narrow, SY - (SY - 1.0)],
                [x - PAD, y - PAD + 0.5 - BTN, narrow, 2.0 * BTN],
                [x - PAD, y - PAD + BTN, narrow, 2.0 - (SY - 1.0)],
                [x, y, 7.0 * SX + 1.0, 3.0 * SY + 1.0],
                [x, y, 3.0 * SY, 2.0 * BTN],
                [x - (SX - 1.0) / 2.0, y - (SY - 1.0) / 2.0, 3.0 * SX, SY],
                [x, PAD + (2.0 + 7.0 / 30.0) * SY - BTN, -1.0, -1.0],
                [x, y + 0.5, -1.0, -1.0],
                [SX, 2.0 * SY - 2.0 * BTN, size.w, 2.0 * BTN],
                [PAD + SX, PAD + 2.0 * SY, 1.0, 1.0],
            ],
        );
    }

    #[test]
    fn scroll_containers_and_filling_backgrounds() {
        let spec = Formspec::parse(
            "formspec_version[4]size[10,8]background9[1,2;0,0;bg.png;true;4]\
             container[1,1]scroll_container[1,1;4,3;s;vertical]button[0,5;2,1;a;A]\
             scroll_container_end[]container_end[]tooltip[a;T]tooltip[1,1;2,2;T]\
             style[a;noclip=true]set_focus[a]",
        );
        let layout = spec.layout();
        close(
            &boxes(&spec),
            &[
                // past each edge by what the position says
                [-1.0, -2.0, 12.0, 12.0],
                [2.0, 2.0, 4.0, 3.0],
                [2.0, 7.0, 2.0, 1.0],
                [1.0, 1.0, 2.0, 2.0],
            ],
        );
        assert!(matches!(
            layout.items[1].element,
            Element::ScrollContainer { .. }
        ));
        assert_eq!(
            layout.items[2].clip,
            Some((Pos { x: 2.0, y: 2.0 }, Size { w: 4.0, h: 3.0 }))
        );
        assert_eq!(layout.items[3].clip, None);
    }

    #[test]
    fn any_formspec_can_be_laid_out() {
        for text in [
            "",
            "size[]button[;;;]",
            "background[0,0;1,1;a;true]",
            "list[context;a;0,0;0,0]size[0,0]",
        ] {
            let _ = Formspec::parse(text).layout();
        }
    }
}
