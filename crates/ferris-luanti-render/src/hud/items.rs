//! Slots of items: the hotbar and inventory elements (`Hud::drawItems` and
//! `drawItemStack`).

use ferris_luanti_proto::content::ItemType;
use ferris_luanti_proto::hud::{HUD_DIR_BOTTOM_TOP, HUD_DIR_RIGHT_LEFT, HUD_DIR_TOP_BOTTOM};
use ferris_luanti_proto::inventory::ItemStack;
use ferris_luanti_proto::wire::V2f;

use super::layer::{self, Look, Rect};
use super::{Context, TEXT_SCALE, font, int};
use crate::camera::Camera;
use crate::image::Rgba;
use crate::picture;
use crate::scene;

/// `HOTBAR_IMAGE_SIZE`: how large a slot's picture is, before scaling.
const SLOT_SIZE: f32 = 48.0;

/// How far from the camera an icon is seen, which with a narrow view makes
/// the icon's depth hardly matter, as when seen straight on.
const ICON_DISTANCE: f32 = 1000.0;

const BLACK_HALF: Rgba = [0, 0, 0, 128];
const RED: Rgba = [255, 0, 0, 255];

/// Which way a row of slots goes and what it holds.
pub(super) struct Row<'a> {
    pub count: i32,
    pub skip: i32,
    pub list: Option<&'a [ItemStack]>,
    /// The chosen slot, counted from 1; 0 for none.
    pub selected: usize,
    pub dir: u32,
    pub background: &'a str,
}

impl Context<'_, '_> {
    fn slot_size(&self) -> i32 {
        int(SLOT_SIZE * self.screen.scale)
    }

    /// How much room is between and around slots.
    fn padding(&self) -> i32 {
        self.slot_size() / 12
    }

    /// The hotbar: one row of slots, or two if one would be wider than the
    /// screen (`Hud::drawHotbar`).
    pub(super) fn hotbar(&mut self, at: [i32; 2], offset: V2f, dir: u32, align: V2f) {
        let list = self.screen.inventory.and_then(|i| i.list("main"));
        let Some(list) = list else {
            return;
        };
        let slots = self.screen.hotbar_slots as i32;
        let selected = self.screen.selected + 1;
        let one = self.slot_size() + self.padding() * 2;
        let items = Some(list.items.as_slice());
        let [screen_width, _] = self.size();
        let row = |count, skip| Row {
            count,
            skip,
            list: items,
            selected,
            dir,
            background: "",
        };
        if (slots * one) as f32 / screen_width as f32 <= 1.0 {
            self.slots(at, offset, align, &row(slots, 0));
        } else {
            let upper = [at[0], at[1] - (self.slot_size() + self.padding())];
            self.slots(upper, offset, align, &row(slots / 2, 0));
            self.slots(at, offset, align, &row(slots, slots / 2));
        }
    }

    /// A row of slots with its first at `at`, moved by `offset` pixels and
    /// aligned (`Hud::drawItems`).
    pub(super) fn slots(&mut self, at: [i32; 2], offset: V2f, align: V2f, row: &Row<'_>) {
        let (size, pad) = (self.slot_size(), self.padding());
        let one = size + pad * 2;
        let (mut width, mut height) = ((row.count - row.skip) * one, one);
        let vertical = row.dir == HUD_DIR_TOP_BOTTOM || row.dir == HUD_DIR_BOTTOM_TOP;
        if vertical {
            (width, height) = (height, width);
        }
        let scale = self.screen.scale;
        let mut pos = [at[0] + int(offset.x * scale), at[1] + int(offset.y * scale)];
        pos[0] = int(pos[0] as f32 + (align.x - 1.0) * (width as f32 * 0.5));
        pos[1] = int(pos[1] as f32 + (align.y - 1.0) * (height as f32 * 0.5));
        // an element can name its own picture to go behind; otherwise the
        // player's hotbar has one
        let background = if row.background.is_empty() {
            self.screen.hotbar_image
        } else {
            row.background
        };
        if !background.is_empty() {
            let to = Rect {
                x0: -pad / 2,
                y0: -pad / 2,
                x1: width + pad / 2,
                y1: height + pad / 2,
            };
            self.picture(background, to.moved(pos[0], pos[1]));
        }
        let shown = row.count.min(row.list.map_or(0, |l| l.len() as i32));
        for i in row.skip..shown {
            let step = match row.dir {
                HUD_DIR_RIGHT_LEFT => [pad + (shown - 1 - i - row.skip) * one, pad],
                HUD_DIR_TOP_BOTTOM => [pad, pad + (i - row.skip) * one],
                HUD_DIR_BOTTOM_TOP => [pad, pad + (shown - 1 - i - row.skip) * one],
                _ => [pad + (i - row.skip) * one, pad],
            };
            let rect = Rect::new(pos[0] + step[0], pos[1] + step[1], size, size);
            let stack = row.list.and_then(|l| l.get(i as usize));
            let chosen = (i + 1) as usize == row.selected;
            let empty = ItemStack::empty();
            self.slot(
                stack.unwrap_or(&empty),
                rect,
                chosen,
                !background.is_empty(),
            );
        }
    }

    /// One slot: a frame if it is chosen, a backing, and the item
    /// (`Hud::drawItem`).
    fn slot(&mut self, stack: &ItemStack, rect: Rect, chosen: bool, has_background: bool) {
        let pad = self.padding();
        if chosen {
            let name = self.screen.hotbar_selected_image;
            if name.is_empty() {
                let (x0, y0, x1, y1) = (rect.x0, rect.y0, rect.x1, rect.y1);
                for edge in [
                    Rect {
                        x0: x0 - pad,
                        y0: y0 - pad,
                        x1: x1 + pad,
                        y1: y0,
                    },
                    Rect {
                        x0: x0 - pad,
                        y0: y1,
                        x1: x1 + pad,
                        y1: y1 + pad,
                    },
                    Rect {
                        x0: x0 - pad,
                        y0,
                        x1: x0,
                        y1,
                    },
                    Rect {
                        x0: x1,
                        y0,
                        x1: x1 + pad,
                        y1,
                    },
                ] {
                    layer::fill(self.image, edge, RED);
                }
            } else {
                let around = Rect {
                    x0: rect.x0 - pad * 2,
                    y0: rect.y0 - pad * 2,
                    x1: rect.x1 + pad * 2,
                    y1: rect.y1 + pad * 2,
                };
                self.picture(name, around);
            }
        }
        if !has_background {
            layer::fill(self.image, rect, BLACK_HALF);
        }
        self.item(stack, rect);
    }

    /// An item in a rectangle, with its wear and count (`drawItemStack`).
    pub(super) fn item(&mut self, stack: &ItemStack, rect: Rect) {
        if stack.is_empty() {
            return;
        }
        let Some(found) = (self.res.items)(&stack.name) else {
            self.picture("unknown_item.png", rect);
            return;
        };
        let def = found.definition.clone();
        let named = scene::said(stack, "inventory_image").unwrap_or(&def.inventory_image.name);
        let overlay = scene::said(stack, "inventory_overlay")
            .unwrap_or(&def.inventory_overlay.name)
            .to_string();
        let flat = !named.is_empty();
        let features = found.node.and_then(|id| (self.res.definition)(id));
        let color = {
            let media = &mut *self.res.media;
            scene::tint(stack, &def, features.as_deref(), &mut |name| {
                scene::palette(name, media)
            })
        };
        let mut overlaid = flat;
        if flat {
            let named = named.to_string();
            self.tinted(&named, rect, color);
        } else {
            let mesh = scene::of_item_icon(
                stack,
                |id| (self.res.definition)(id),
                &mut *self.res.items,
                &mut *self.res.media,
            );
            if mesh.faces.is_empty() {
                self.tinted("no_texture.png", rect, [255; 4]);
                overlaid = true;
            } else {
                self.icon(&mesh, rect);
                overlaid = def.item_type == ItemType::Node;
            }
        }
        if overlaid && !overlay.is_empty() {
            self.picture(&overlay, rect);
        }
        if def.item_type == ItemType::Tool && stack.wear != 0 {
            self.wear_bar(stack, &def, rect);
        }
        self.count(stack, rect);
    }

    /// A texture over `to`, multiplied by a color.
    fn tinted(&mut self, name: &str, to: Rect, tint: Rgba) {
        let Some(texture) = self.texture(name).cloned() else {
            return;
        };
        let whole = Rect::new(0, 0, texture.width() as i32, texture.height() as i32);
        layer::blit(self.image, &texture, whole, to, tint, None);
    }

    /// An icon mesh seen from the front and drawn over `rect`.
    fn icon(&mut self, mesh: &scene::Mesh, rect: Rect) {
        let (w, h) = (rect.width().max(1) as u32, rect.height().max(1) as u32);
        // a very narrow view from very far away is straight on, and shows
        // from -1 to 1 up and down
        let aspect = w as f32 / h as f32;
        let widening = (1.6 / aspect).sqrt().clamp(1.0, 1.4);
        let mut camera = Camera::at(ferris_luanti_proto::wire::V3f {
            x: 0.0,
            y: 0.0,
            z: -ICON_DISTANCE,
        });
        camera.fov = (2.0 * (1.0 / ICON_DISTANCE).atan() / widening).to_degrees();
        let media = &mut *self.res.media;
        let seen = picture::take(mesh, &camera, w, h, [0; 4], |name| media(name));
        let whole = Rect::new(0, 0, w as i32, h as i32);
        layer::blit(self.image, &seen, whole, rect, [255; 4], None);
    }

    /// The bar under a worn tool.
    fn wear_bar(
        &mut self,
        stack: &ItemStack,
        def: &ferris_luanti_proto::content::ItemDefinition,
        rect: Rect,
    ) {
        let height = rect.height() / 16;
        let pad = (rect.width() / 16, rect.height() / 16);
        let bar = Rect {
            x0: rect.x0 + pad.0,
            y0: rect.y1 - pad.1 - height,
            x1: rect.x1 - pad.0,
            y1: rect.y1 - pad.1,
        };
        let wear = f32::from(stack.wear) / 65535.0;
        let mid = (wear * bar.x0 as f32 + (1.0 - wear) * bar.x1 as f32) as i32;
        let color = match &def.wear_bar {
            Some(params) => wear_bar_color(params, 1.0 - wear),
            None => {
                let steps = ((wear * 600.0).floor() as i32).min(511);
                let steps = (steps + 10).min(511);
                if steps <= 255 {
                    [steps as u8, 255, 0, 255]
                } else {
                    [255, (511 - steps) as u8, 0, 255]
                }
            }
        };
        layer::fill(self.image, Rect { x1: mid, ..bar }, color);
        layer::fill(self.image, Rect { x0: mid, ..bar }, [0, 0, 0, 255]);
    }

    /// The number of items in the corner (or where the stack's metadata puts
    /// it).
    fn count(&mut self, stack: &ItemStack, rect: Rect) {
        let meta = |key| scene::said(stack, key).map(str::to_string);
        let text = match meta("count_meta") {
            Some(text) => text,
            None if stack.count >= 2 => stack.count.to_string(),
            None => return,
        };
        let scale = (TEXT_SCALE.round() as u32).max(1);
        let [w, h] = font::size(&text, scale).map(|n| n as i32);
        let alignment: i32 = meta("count_alignment")
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        let (ax, ay) = (alignment & 3, (alignment >> 2) & 3);
        let x = match ax {
            1 => rect.x0,
            2 => (rect.x0 + rect.x1 - w) / 2,
            3 => rect.x1 - w,
            _ => rect.x1 - w,
        };
        let y = match ay {
            1 => rect.y0,
            2 => (rect.y0 + rect.y1 - h) / 2,
            _ => rect.y1 - h,
        };
        let look = Look {
            color: [255; 4],
            scale,
            bold: false,
            italic: false,
        };
        layer::text(self.image, &text, [x, y], look);
    }
}

/// The color of a wear bar when this much of the tool's life is left
/// (`WearBarParams::getWearBarColor`).
fn wear_bar_color(params: &ferris_luanti_proto::content::WearBar, left: f32) -> Rgba {
    let mut stops: Vec<(f32, Rgba)> = params
        .stops
        .iter()
        .map(|&(at, c)| (at, [c.r, c.g, c.b, c.a]))
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(&last) = stops.last() else {
        return [255; 4];
    };
    let Some(upper) = stops.iter().position(|&(at, _)| at > left) else {
        return last.1;
    };
    if upper == 0 {
        return stops[0].1;
    }
    let ((low, low_color), (high, high_color)) = (stops[upper - 1], stops[upper]);
    if !params.blend_linear {
        return low_color;
    }
    let part = (left - low) / (high - low);
    std::array::from_fn(|i| {
        (f32::from(low_color[i]) * (1.0 - part) + f32::from(high_color[i]) * part) as u8
    })
}
