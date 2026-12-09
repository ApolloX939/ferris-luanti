//! Elements that follow the world: waypoints and the compass.

use ferris_luanti_proto::hud::HudElement;
use ferris_luanti_proto::wire::V3f;

use super::layer::{self, Look, Rect};
use super::{Context, TEXT_SCALE, font, int};
use crate::image::Image;

/// `HUD_COMPASS_ROTATE`: the picture turns.
const COMPASS_ROTATE: u32 = 0;
/// `HUD_COMPASS_ROTATE_REVERSE`.
const COMPASS_ROTATE_REVERSE: u32 = 1;
/// `HUD_COMPASS_TRANSLATE`: the picture slides.
const COMPASS_TRANSLATE: u32 = 2;
/// `HUD_COMPASS_TRANSLATE_REVERSE`.
const COMPASS_TRANSLATE_REVERSE: u32 = 3;

/// How far away a waypoint is, down to `1 / precision`, with its unit.
pub(super) fn distance_text(precision: f32, away: f32, unit: &str) -> String {
    format!("{}{unit}", (precision * away).floor() / precision)
}

impl Context<'_, '_> {
    /// Where on the screen a place in the world is seen, or `None` if it is
    /// behind the eye (`Hud::calculateScreenPos`).
    pub(super) fn seen_at(&self, world: V3f) -> Option<[i32; 2]> {
        let [width, height] = self.size();
        let projection = self.screen.camera.projection(width as u32, height as u32);
        let view = projection.view(world);
        if view[2] <= 0.0 {
            return None;
        }
        let at = projection.screen(view);
        Some([at[0] as i32, at[1] as i32])
    }

    /// A waypoint: a name and how far away it is (`HUD_ELEM_WAYPOINT`).
    pub(super) fn waypoint(&mut self, e: &HudElement) {
        let Some(mut at) = self.seen_at(e.world_pos) else {
            return;
        };
        at[0] += int(e.offset.x);
        at[1] += int(e.offset.y);
        let color = [
            (e.number >> 16) as u8,
            (e.number >> 8) as u8,
            e.number as u8,
            255,
        ];
        let scale = (TEXT_SCALE.round() as u32).max(1);
        let look = Look {
            color,
            scale,
            bold: false,
            italic: false,
        };
        let line = font::CELL[1] as i32 * scale as i32;
        // the item field holds the precision plus one, where 0 is 10
        let precision = if e.item == 0 {
            10.0
        } else {
            e.item as f32 - 1.0
        };
        let with_distance = precision > 0.0;
        let height = if with_distance { 2 * line } else { line };
        at[1] += int((e.align.y - 1.0) * height as f32 / 2.0);
        let [name_width, _] = font::size(&e.name, scale);
        let x = at[0] + int((e.align.x - 1.0) * name_width as f32 / 2.0);
        layer::text(self.image, &e.name, [x, at[1]], look);
        if with_distance {
            let p = self.screen.position;
            let away = ((p.x - e.world_pos.x).powi(2)
                + (p.y - e.world_pos.y).powi(2)
                + (p.z - e.world_pos.z).powi(2))
            .sqrt();
            let text = distance_text(precision, away, &e.text);
            let [width, _] = font::size(&text, scale);
            let x = at[0] + int((e.align.x - 1.0) * width as f32 / 2.0);
            layer::text(self.image, &text, [x, at[1] + line], look);
        }
    }

    /// A picture at a place in the world (`HUD_ELEM_IMAGE_WAYPOINT`).
    pub(super) fn image_waypoint(&mut self, e: &HudElement) {
        if let Some(at) = self.seen_at(e.world_pos) {
            self.image_element(e, at);
        }
    }

    /// A picture that shows which way the player faces (`HUD_ELEM_COMPASS`).
    pub(super) fn compass(&mut self, e: &HudElement, at: [i32; 2]) {
        let [width, height] = self.size();
        let Some(texture) = self.texture(&e.text).cloned() else {
            return;
        };
        let percent = |v: f32, whole: i32| {
            if v < 0.0 {
                (f64::from(whole) * (f64::from(v) * -0.01)) as i32
            } else {
                v as i32
            }
        };
        let size = [percent(e.size.x, width), percent(e.size.y, height)];
        if size[0] <= 0 || size[1] <= 0 {
            return;
        }
        // which way the camera looks, as a turn from facing +z, the way
        // Luanti counts it
        let facing = (-self.screen.camera.yaw).rem_euclid(360.0);
        let angle = (-facing) as i32;
        let angle = (angle + e.number as i32) % 360;
        let scale = self.screen.scale;
        let to = Rect::new(
            at[0] + int((e.align.x - 1.0) * size[0] as f32 / 2.0) + int(e.offset.x * scale),
            at[1] + int((e.align.y - 1.0) * size[1] as f32 / 2.0) + int(e.offset.y * scale),
            size[0],
            size[1],
        );
        match e.dir {
            COMPASS_ROTATE => self.turned(&texture, to, angle),
            COMPASS_ROTATE_REVERSE => self.turned(&texture, to, -angle),
            COMPASS_TRANSLATE => self.slid(e, &texture, to, angle),
            COMPASS_TRANSLATE_REVERSE => self.slid(e, &texture, to, -angle),
            _ => {}
        }
    }

    /// The picture turned counterclockwise by `angle` degrees about the
    /// middle of `to`, to which it is first stretched.
    fn turned(&mut self, texture: &Image, to: Rect, angle: i32) {
        let (sin, cos) = (angle as f32).to_radians().sin_cos();
        let (half_w, half_h) = (to.width() as f32 / 2.0, to.height() as f32 / 2.0);
        for y in to.y0..to.y1 {
            for x in to.x0..to.x1 {
                // where the pixel is in the rectangle, from -1 to 1 and up
                let (px, py) = (
                    (x as f32 + 0.5 - to.x0 as f32 - half_w) / half_w,
                    -(y as f32 + 0.5 - to.y0 as f32 - half_h) / half_h,
                );
                // what turned onto it is a turn the other way
                let (sx, sy) = (px * cos + py * sin, -px * sin + py * cos);
                if sx.abs() > 1.0 || sy.abs() > 1.0 {
                    continue;
                }
                let u = ((sx + 1.0) / 2.0 * texture.width() as f32) as u32;
                let v = ((1.0 - sy) / 2.0 * texture.height() as f32) as u32;
                if let Some(color) = texture.pixel(u, v) {
                    layer::plot(self.image, x, y, color);
                }
            }
        }
    }

    /// The picture slid along by `angle` degrees of a turn, repeated to fill
    /// `to`, at the height of `to` (`Hud::drawCompassTranslate`).
    fn slid(&mut self, e: &HudElement, texture: &Image, to: Rect, angle: i32) {
        let (tw, th) = (texture.width() as i32, texture.height() as i32);
        let size = [
            int(to.height() as f32 * e.scale.x * tw as f32 / th as f32),
            int(to.height() as f32 * e.scale.y),
        ];
        if size[0] <= 0 || size[1] <= 0 {
            return;
        }
        let whole = Rect::new(0, 0, tw, th);
        let mut place = Rect::new(
            to.x0 + (to.width() - size[0]) / 2 + angle * size[0] / 360,
            to.y0 + (to.height() - size[1]) / 2,
            size[0],
            size[1],
        );
        while place.x0 > to.x0 {
            place = place.moved(-size[0], 0);
        }
        while place.x0 < to.x1 {
            layer::blit(self.image, texture, whole, place, [255; 4], Some(to));
            place = place.moved(size[0], 0);
        }
    }
}
