//! Where a picture is taken from.

use ferris_luanti_proto::wire::V3f;

/// Luanti's default `fov` setting, in degrees.
pub const DEFAULT_FOV: f32 = 72.0;

/// An eye in the world: positions in nodes, angles in degrees as Luanti has
/// them (yaw 0 faces +z and 90 faces -x; a positive pitch looks down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Where the eye is.
    pub position: V3f,
    /// Which way it faces.
    pub yaw: f32,
    /// How far it looks down.
    pub pitch: f32,
    /// The field of view setting.
    pub fov: f32,
}

/// A camera made ready for a picture of one size.
#[derive(Debug, Clone, Copy)]
pub struct Projection {
    eye: V3f,
    right: V3f,
    up: V3f,
    forward: V3f,
    /// The middle of the picture, in pixels.
    middle: [f32; 2],
    /// How many pixels from the middle a point is that is as far to the side
    /// as it is ahead.
    focal: f32,
}

impl Camera {
    /// An eye at `position` facing +z, level.
    pub fn at(position: V3f) -> Self {
        Self {
            position,
            yaw: 0.0,
            pitch: 0.0,
            fov: DEFAULT_FOV,
        }
    }

    /// Which ways are to the right and up in what it sees.
    pub(crate) fn axes(&self) -> [V3f; 2] {
        let projection = self.projection(1, 1);
        [projection.right, projection.up]
    }

    /// This camera for a picture `width` by `height` pixels.
    ///
    /// As in Luanti, the field of view is up and down, and a picture narrower
    /// than 16:10 shows more that way (`Camera::updateViewingRange`).
    pub fn projection(&self, width: u32, height: u32) -> Projection {
        let (sin_yaw, cos_yaw) = self.yaw.to_radians().sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.to_radians().sin_cos();
        let aspect = width as f32 / height as f32;
        let fov = self.fov.to_radians() * (1.6 / aspect).sqrt().clamp(1.0, 1.4);
        Projection {
            eye: self.position,
            right: V3f {
                x: cos_yaw,
                y: 0.0,
                z: sin_yaw,
            },
            up: V3f {
                x: -sin_yaw * sin_pitch,
                y: cos_pitch,
                z: cos_yaw * sin_pitch,
            },
            forward: V3f {
                x: -sin_yaw * cos_pitch,
                y: -sin_pitch,
                z: cos_yaw * cos_pitch,
            },
            middle: [width as f32 / 2.0, height as f32 / 2.0],
            focal: height as f32 / 2.0 / (fov / 2.0).tan(),
        }
    }
}

impl Projection {
    /// A point of the world in the camera's own space: how far it is to the
    /// right, up, and ahead.
    pub fn view(&self, point: V3f) -> [f32; 3] {
        let from = [
            point.x - self.eye.x,
            point.y - self.eye.y,
            point.z - self.eye.z,
        ];
        [self.right, self.up, self.forward]
            .map(|axis| from[0] * axis.x + from[1] * axis.y + from[2] * axis.z)
    }

    /// Where in the picture a point of the camera's space appears: pixels
    /// from the left and from the top. It must be ahead of the camera.
    pub fn screen(&self, [right, up, ahead]: [f32; 3]) -> [f32; 2] {
        let scale = self.focal / ahead;
        [self.middle[0] + right * scale, self.middle[1] - up * scale]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    /// Where a point appears in a 160 by 100 picture.
    fn appears(camera: Camera, point: V3f) -> [f32; 2] {
        let projection = camera.projection(160, 100);
        projection.screen(projection.view(point))
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    #[test]
    fn what_is_straight_ahead_is_in_the_middle() {
        let camera = Camera::at(v(1.0, 2.0, 3.0));
        assert!(close(appears(camera, v(1.0, 2.0, 8.0)), [80.0, 50.0]));
    }

    #[test]
    fn x_is_to_the_right_and_y_is_up() {
        let camera = Camera::at(v(0.0, 0.0, 0.0));
        let at = appears(camera, v(1.0, 1.0, 5.0));
        assert!(at[0] > 80.0 && at[1] < 50.0, "{at:?}");
        // a node there is as wide as it is tall
        assert!((at[0] - 80.0 - (50.0 - at[1])).abs() < 0.01, "{at:?}");
    }

    #[test]
    fn a_yaw_of_90_faces_negative_x() {
        let mut camera = Camera::at(v(0.0, 0.0, 0.0));
        camera.yaw = 90.0;
        assert!(close(appears(camera, v(-5.0, 0.0, 0.0)), [80.0, 50.0]));
        assert!(appears(camera, v(-5.0, 0.0, 1.0))[0] > 80.0);
    }

    #[test]
    fn a_positive_pitch_looks_down() {
        let mut camera = Camera::at(v(0.0, 0.0, 0.0));
        camera.pitch = 90.0;
        assert!(close(appears(camera, v(0.0, -5.0, 0.0)), [80.0, 50.0]));
        // what was ahead is now at the top of the picture
        assert!(appears(camera, v(0.0, -5.0, 1.0))[1] < 50.0);
    }

    #[test]
    fn the_field_of_view_is_up_and_down_on_a_wide_picture() {
        // half of 72 degrees above the middle is the top edge, at 16:10
        let camera = Camera::at(v(0.0, 0.0, 0.0));
        let up = 36f32.to_radians().tan();
        assert!(close(appears(camera, v(0.0, up, 1.0)), [80.0, 0.0]));
    }

    #[test]
    fn a_tall_picture_shows_more_up_and_down() {
        // Luanti multiplies by sqrt(1.6 / aspect), at most 1.4
        let projection = Camera::at(v(0.0, 0.0, 0.0)).projection(100, 100);
        let up = (36.0 * 1.6f32.sqrt()).to_radians().tan();
        let at = projection.screen(projection.view(v(0.0, up, 1.0)));
        assert!(close(at, [50.0, 0.0]), "{at:?}");
    }
}
