//! Drawing textured triangles into a picture.

use ferris_luanti_proto::content::AlphaMode;
use ferris_luanti_proto::wire::V3f;

use crate::camera::{Camera, Projection};
use crate::image::{Image, Rgba};

/// A corner of a triangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    /// Where in the world, in nodes.
    pub position: V3f,
    /// Where in the texture: 0, 0 is its top left and 1, 1 its bottom right.
    /// Beyond that the texture repeats.
    pub uv: [f32; 2],
    /// What red, green and blue are multiplied by.
    pub color: [f32; 3],
}

/// How near the camera a thing is cut off, in nodes (`BS * 0.1` in Luanti).
const NEAR: f32 = 0.1;

/// A picture being drawn from a camera.
#[derive(Debug)]
pub struct Canvas {
    image: Image,
    projection: Projection,
    /// For each pixel, 1 divided by how far ahead the thing drawn there is: 0
    /// where there is nothing.
    nearness: Vec<f32>,
}

/// A corner in the camera's space.
#[derive(Clone, Copy)]
struct Seen {
    view: [f32; 3],
    uv: [f32; 2],
    color: [f32; 3],
}

impl Seen {
    /// The point a part `t` of the way from here to `to`.
    fn toward(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            view: std::array::from_fn(|i| mix(self.view[i], to.view[i])),
            uv: std::array::from_fn(|i| mix(self.uv[i], to.uv[i])),
            color: std::array::from_fn(|i| mix(self.color[i], to.color[i])),
        }
    }
}

impl Canvas {
    /// An empty picture, all of the color `background`.
    pub fn new(camera: &Camera, width: u32, height: u32, background: Rgba) -> Self {
        Self {
            image: Image::new(width, height, background),
            projection: camera.projection(width, height),
            nearness: vec![0.0; width as usize * height as usize],
        }
    }

    /// A picture to draw further things on, all of them in front of what it
    /// already shows.
    pub fn over(camera: &Camera, image: Image) -> Self {
        let size = image.width() as usize * image.height() as usize;
        Self {
            projection: camera.projection(image.width(), image.height()),
            image,
            nearness: vec![0.0; size],
        }
    }

    /// Draws a triangle where nothing nearer has been drawn: what is just as
    /// near is drawn over.
    ///
    /// `alpha` says what the texture's alpha means: nothing when opaque; when
    /// clipping, pixels more transparent than not are holes; when blending,
    /// the pixel is mixed with what is there, and hides nothing drawn later,
    /// so draw those last and the farthest first.
    ///
    /// The front is where the corners go round clockwise. With
    /// `backface_culling` the back is not drawn.
    pub fn triangle(
        &mut self,
        corners: [Vertex; 3],
        texture: &Image,
        backface_culling: bool,
        alpha: AlphaMode,
    ) {
        let seen = corners.map(|c| Seen {
            view: self.projection.view(c.position),
            uv: c.uv,
            color: c.color,
        });
        // cut off what is nearer than NEAR, which leaves up to four corners
        let mut kept = Vec::with_capacity(4);
        for i in 0..3 {
            let (from, to) = (seen[i], seen[(i + 1) % 3]);
            let (ahead, next) = (from.view[2], to.view[2]);
            if ahead >= NEAR {
                kept.push(from);
            }
            if (ahead >= NEAR) != (next >= NEAR) {
                kept.push(from.toward(to, (NEAR - ahead) / (next - ahead)));
            }
        }
        for i in 2..kept.len() {
            self.fill(
                [kept[0], kept[i - 1], kept[i]],
                texture,
                backface_culling,
                alpha,
            );
        }
    }

    /// Draws a triangle that is wholly ahead.
    fn fill(
        &mut self,
        mut corners: [Seen; 3],
        texture: &Image,
        backface_culling: bool,
        alpha: AlphaMode,
    ) {
        let mut at = corners.map(|c| self.projection.screen(c.view));
        // twice the area of the triangle a, b, p, positive when clockwise
        let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let mut area = edge(at[0], at[1], at[2]);
        if area == 0.0 || !area.is_finite() || (backface_culling && area < 0.0) {
            return;
        }
        if area < 0.0 {
            // a back is drawn by taking its corners the other way round
            at.swap(1, 2);
            corners.swap(1, 2);
            area = -area;
        }
        // a pixel exactly on an edge belongs to the triangle on one side of
        // it: the one for which it is a top or a left edge
        let owns = |a: [f32; 2], b: [f32; 2]| b[1] < a[1] || (b[1] == a[1] && b[0] > a[0]);
        let owned = [owns(at[1], at[2]), owns(at[2], at[0]), owns(at[0], at[1])];
        // the pixels it may cover
        let span = |axis: usize, size: u32| {
            let low = at.iter().map(|p| p[axis]).fold(f32::INFINITY, f32::min);
            let high = at.iter().map(|p| p[axis]).fold(f32::NEG_INFINITY, f32::max);
            // converting a float to an integer saturates
            (low.floor().max(0.0) as u32)..(high.ceil().max(0.0) as u32).min(size)
        };
        let width = self.image.width();
        // what changes evenly over the screen is divided by the distance
        let near = corners.map(|c| 1.0 / c.view[2]);
        for y in span(1, self.image.height()) {
            for x in span(0, width) {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                // how much each corner counts here: none negative if inside
                let weight = [
                    edge(at[1], at[2], p) / area,
                    edge(at[2], at[0], p) / area,
                    edge(at[0], at[1], p) / area,
                ];
                if (0..3).any(|i| weight[i] < 0.0 || (weight[i] == 0.0 && !owned[i])) {
                    continue;
                }
                let nearness: f32 = (0..3).map(|i| weight[i] * near[i]).sum();
                let index = y as usize * width as usize + x as usize;
                if nearness < self.nearness[index] {
                    continue;
                }
                let mix = |value: fn(&Seen) -> f32| {
                    (0..3)
                        .map(|i| weight[i] * near[i] * value(&corners[i]))
                        .sum::<f32>()
                        / nearness
                };
                let texel = sample(texture, [mix(|c| c.uv[0]), mix(|c| c.uv[1])]);
                if alpha == AlphaMode::Clip && texel[3] < 128 {
                    continue;
                }
                let color = [
                    mix(|c| c.color[0]),
                    mix(|c| c.color[1]),
                    mix(|c| c.color[2]),
                ];
                let shade = |i: usize| (f32::from(texel[i]) * color[i]).round();
                let mut out = [shade(0), shade(1), shade(2)];
                if alpha == AlphaMode::Blend {
                    // seen through: mixed with what is there, and in front of
                    // nothing drawn after
                    let part = f32::from(texel[3]) / 255.0;
                    let under = self.image.pixel(x, y).unwrap_or_default();
                    for i in 0..3 {
                        out[i] = (out[i] * part + f32::from(under[i]) * (1.0 - part)).round();
                    }
                } else {
                    self.nearness[index] = nearness;
                }
                let [r, g, b] = out.map(|v| v as u8);
                self.image.set_pixel(x, y, [r, g, b, 255]);
            }
        }
    }

    /// How the camera sees things in this picture.
    pub fn projection(&self) -> Projection {
        self.projection
    }

    /// The picture as drawn.
    pub fn into_image(self) -> Image {
        self.image
    }
}

/// The pixel of a texture at `uv`, repeating it.
fn sample(texture: &Image, uv: [f32; 2]) -> Rgba {
    let at = |position: f32, size: u32| {
        ((position.rem_euclid(1.0) * size as f32) as u32).min(size.saturating_sub(1))
    };
    texture
        .pixel(at(uv[0], texture.width()), at(uv[1], texture.height()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKY: Rgba = [0, 0, 255, 255];
    const RED: Rgba = [255, 0, 0, 255];
    const GREEN: Rgba = [0, 255, 0, 255];
    const WHITE: Rgba = [255, 255, 255, 255];
    const BLACK: Rgba = [0, 0, 0, 255];

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    fn canvas() -> Canvas {
        Canvas::new(&Camera::at(v(0.0, 0.0, 0.0)), 160, 100, SKY)
    }

    /// Draws four corners, given clockwise from the texture's top left.
    fn quad(canvas: &mut Canvas, corners: [V3f; 4], texture: &Image, cull: bool) {
        let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let c: [Vertex; 4] = std::array::from_fn(|i| Vertex {
            position: corners[i],
            uv: uv[i],
            color: [1.0; 3],
        });
        canvas.triangle([c[0], c[1], c[2]], texture, cull, AlphaMode::Clip);
        canvas.triangle([c[0], c[2], c[3]], texture, cull, AlphaMode::Clip);
    }

    /// A square facing the camera, `half` wide and tall to each side.
    fn square(canvas: &mut Canvas, half: f32, ahead: f32, texture: &Image) {
        let corners = [
            v(-half, half, ahead),
            v(half, half, ahead),
            v(half, -half, ahead),
            v(-half, -half, ahead),
        ];
        quad(canvas, corners, texture, true);
    }

    #[test]
    fn a_square_ahead_is_drawn_and_the_rest_is_left() {
        let mut canvas = canvas();
        square(&mut canvas, 1.0, 4.0, &Image::new(1, 1, RED));
        let image = canvas.into_image();
        assert_eq!(image.pixel(80, 50), Some(RED));
        assert_eq!(image.pixel(5, 5), Some(SKY));
        assert_eq!(image.pixel(155, 95), Some(SKY));
    }

    #[test]
    fn a_texture_appears_the_right_way_up() {
        let mut texture = Image::new(2, 2, RED);
        texture.set_pixel(1, 0, GREEN);
        texture.set_pixel(0, 1, WHITE);
        texture.set_pixel(1, 1, BLACK);
        let mut canvas = canvas();
        square(&mut canvas, 1.0, 2.0, &texture);
        let image = canvas.into_image();
        assert_eq!(image.pixel(70, 40), Some(RED));
        assert_eq!(image.pixel(90, 40), Some(GREEN));
        assert_eq!(image.pixel(70, 60), Some(WHITE));
        assert_eq!(image.pixel(90, 60), Some(BLACK));
    }

    #[test]
    fn what_is_nearer_hides_what_is_farther() {
        for far_first in [true, false] {
            let mut canvas = canvas();
            let (near, far) = (Image::new(1, 1, RED), Image::new(1, 1, GREEN));
            if far_first {
                square(&mut canvas, 3.0, 6.0, &far);
                square(&mut canvas, 0.5, 4.0, &near);
            } else {
                square(&mut canvas, 0.5, 4.0, &near);
                square(&mut canvas, 3.0, 6.0, &far);
            }
            let image = canvas.into_image();
            assert_eq!(image.pixel(80, 50), Some(RED));
            assert_eq!(image.pixel(80, 20), Some(GREEN));
        }
    }

    #[test]
    fn a_hole_in_a_texture_shows_what_is_behind() {
        let mut canvas = canvas();
        square(&mut canvas, 1.0, 4.0, &Image::new(1, 1, [255, 0, 0, 0]));
        square(&mut canvas, 3.0, 6.0, &Image::new(1, 1, GREEN));
        assert_eq!(canvas.into_image().pixel(80, 50), Some(GREEN));
    }

    #[test]
    fn what_reaches_behind_the_camera_is_cut_off_there() {
        // a floor one node below, from behind the camera to far ahead
        let corners = [
            v(-50.0, -1.0, 50.0),
            v(50.0, -1.0, 50.0),
            v(50.0, -1.0, -50.0),
            v(-50.0, -1.0, -50.0),
        ];
        let mut canvas = canvas();
        quad(&mut canvas, corners, &Image::new(1, 1, RED), true);
        let image = canvas.into_image();
        assert_eq!(image.pixel(80, 99), Some(RED));
        assert_eq!(image.pixel(0, 99), Some(RED));
        assert_eq!(image.pixel(80, 55), Some(RED));
        assert_eq!(image.pixel(80, 45), Some(SKY));
        assert_eq!(image.pixel(80, 0), Some(SKY));
    }

    #[test]
    fn a_texture_shrinks_with_distance_across_one_triangle() {
        // a floor from 2 to 10 ahead, red on the near half of its texture.
        // The middle, 6 ahead, is far above the middle of what is on screen.
        let mut texture = Image::new(1, 2, GREEN);
        texture.set_pixel(0, 1, RED);
        let corners = [
            v(-2.0, -1.0, 10.0),
            v(2.0, -1.0, 10.0),
            v(2.0, -1.0, 2.0),
            v(-2.0, -1.0, 2.0),
        ];
        let mut canvas = canvas();
        quad(&mut canvas, corners, &texture, true);
        let image = canvas.into_image();
        // 6 ahead and 1 down is row 50 + 68.8 / 6 = 61.5
        assert_eq!(image.pixel(80, 63), Some(RED));
        assert_eq!(image.pixel(80, 60), Some(GREEN));
    }

    #[test]
    fn a_back_is_drawn_only_without_culling() {
        let mirrored = [
            v(1.0, 1.0, 4.0),
            v(-1.0, 1.0, 4.0),
            v(-1.0, -1.0, 4.0),
            v(1.0, -1.0, 4.0),
        ];
        for (cull, expected) in [(true, SKY), (false, RED)] {
            let mut canvas = canvas();
            quad(&mut canvas, mirrored, &Image::new(1, 1, RED), cull);
            assert_eq!(canvas.into_image().pixel(80, 50), Some(expected));
        }
    }

    #[test]
    fn the_corners_color_multiplies_the_textures() {
        let corner = |x: f32, y: f32| Vertex {
            position: v(x, y, 2.0),
            uv: [0.0, 0.0],
            color: [0.5, 0.0, 1.0],
        };
        let mut canvas = canvas();
        let texture = Image::new(1, 1, [200, 200, 100, 255]);
        canvas.triangle(
            [corner(-3.0, -3.0), corner(0.0, 3.0), corner(3.0, -3.0)],
            &texture,
            true,
            AlphaMode::Clip,
        );
        assert_eq!(canvas.into_image().pixel(80, 50), Some([100, 0, 100, 255]));
    }

    #[test]
    fn of_two_in_the_same_place_the_later_shows() {
        let mut canvas = canvas();
        square(&mut canvas, 1.0, 4.0, &Image::new(1, 1, RED));
        square(&mut canvas, 1.0, 4.0, &Image::new(1, 1, GREEN));
        assert_eq!(canvas.into_image().pixel(80, 50), Some(GREEN));
    }

    /// Draws a square `ahead` of the camera in one color, with an alpha mode.
    fn pane(canvas: &mut Canvas, half: f32, ahead: f32, color: Rgba, alpha: AlphaMode) {
        let corner = |x: f32, y: f32| Vertex {
            position: v(x, y, ahead),
            uv: [0.0, 0.0],
            color: [1.0; 3],
        };
        let c = [
            corner(-half, half),
            corner(half, half),
            corner(half, -half),
            corner(-half, -half),
        ];
        let texture = Image::new(1, 1, color);
        canvas.triangle([c[0], c[1], c[2]], &texture, true, alpha);
        canvas.triangle([c[0], c[2], c[3]], &texture, true, alpha);
    }

    #[test]
    fn an_opaque_face_has_no_holes() {
        let mut canvas = canvas();
        pane(&mut canvas, 1.0, 4.0, [255, 0, 0, 0], AlphaMode::Opaque);
        assert_eq!(canvas.into_image().pixel(80, 50), Some(RED));
    }

    #[test]
    fn a_blended_face_mixes_with_what_is_behind_it() {
        let mut canvas = canvas();
        pane(&mut canvas, 3.0, 6.0, GREEN, AlphaMode::Opaque);
        pane(&mut canvas, 1.0, 4.0, [255, 0, 0, 51], AlphaMode::Blend);
        assert_eq!(canvas.into_image().pixel(80, 50), Some([51, 204, 0, 255]));
    }

    #[test]
    fn a_blended_face_hides_nothing_and_is_hidden_by_what_is_nearer() {
        let mut canvas = canvas();
        pane(&mut canvas, 1.0, 4.0, [255, 0, 0, 51], AlphaMode::Blend);
        // drawn later and farther: not hidden by the blended one
        pane(&mut canvas, 3.0, 6.0, GREEN, AlphaMode::Opaque);
        assert_eq!(canvas.into_image().pixel(80, 50), Some(GREEN));
        let mut canvas = super::tests::canvas();
        pane(&mut canvas, 1.0, 4.0, GREEN, AlphaMode::Opaque);
        pane(&mut canvas, 3.0, 6.0, [255, 0, 0, 51], AlphaMode::Blend);
        assert_eq!(canvas.into_image().pixel(80, 50), Some(GREEN));
    }

    #[test]
    fn a_blended_squares_two_halves_do_not_overlap() {
        let mut canvas = canvas();
        pane(
            &mut canvas,
            1.0,
            2.0,
            [255, 255, 255, 128],
            AlphaMode::Blend,
        );
        let image = canvas.into_image();
        let seen: std::collections::BTreeSet<Rgba> = (0..160)
            .flat_map(|x| (0..100).map(move |y| (x, y)))
            .filter_map(|(x, y)| image.pixel(x, y))
            .collect();
        // the sky, and the square over the sky: nothing blended twice
        assert_eq!(seen.len(), 2, "{seen:?}");
    }
}
