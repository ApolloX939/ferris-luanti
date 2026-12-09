//! A picture of a mesh.

use crate::camera::Camera;
use crate::canvas::Canvas;
use crate::image::{Image, Rgba};
use crate::scene::Mesh;

/// Draws `mesh` as `camera` sees it, over the color `sky`. `media` gives the
/// file of a texture name; a texture it does not give, or that cannot be
/// read, is drawn as a magenta and black checker.
pub fn take(
    mesh: &Mesh,
    camera: &Camera,
    width: u32,
    height: u32,
    sky: Rgba,
    mut media: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Image {
    let textures: Vec<Image> = mesh
        .textures
        .iter()
        .map(|name| {
            media(name)
                .and_then(|file| Image::from_png(&file).ok())
                .unwrap_or_else(missing)
        })
        .collect();
    let mut canvas = Canvas::new(camera, width, height, sky);
    for face in &mesh.faces {
        let Some(texture) = textures.get(face.texture) else {
            continue;
        };
        let [a, b, c, d] = face.corners;
        canvas.triangle([a, b, c], texture, face.backface_culling);
        canvas.triangle([a, c, d], texture, face.backface_culling);
    }
    canvas.into_image()
}

/// What stands in for a texture there is no file of.
fn missing() -> Image {
    let mut image = Image::new(2, 2, [255, 0, 255, 255]);
    image.set_pixel(1, 0, [0, 0, 0, 255]);
    image.set_pixel(0, 1, [0, 0, 0, 255]);
    image
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::wire::V3f;

    use super::*;
    use crate::scene::of_blocks;
    use crate::scene::tests::{STONE, at, block, definition};

    const SKY: Rgba = [1, 2, 3, 255];

    /// Every side of the stone has its own colors in its four quarters:
    /// red counts the side, green the quarter.
    fn media(name: &str) -> Option<Vec<u8>> {
        let sides = ["top", "bottom", "east", "west", "north", "south"];
        let side = sides
            .iter()
            .position(|side| name == format!("stone_{side}.png"))? as u8;
        let mut image = Image::new(2, 2, SKY);
        for quarter in 0..4 {
            image.set_pixel(quarter % 2, quarter / 2, color(side, quarter as u8));
        }
        Some(image.to_png())
    }

    fn color(side: u8, quarter: u8) -> Rgba {
        [40 * (side + 1), 60 * quarter, 200, 255]
    }

    /// The colors of the four quarters of the face a camera two nodes from a
    /// stone at 5, 5, 5 sees.
    fn seen(position: [f32; 3], yaw: f32, pitch: f32) -> [Option<Rgba>; 4] {
        let block = block(&[(at(5, 5, 5), STONE)]);
        let mesh = of_blocks(&[(at(0, 0, 0), &block)], definition);
        let [x, y, z] = position;
        let mut camera = Camera::at(V3f { x, y, z });
        (camera.yaw, camera.pitch) = (yaw, pitch);
        let image = take(&mesh, &camera, 160, 100, SKY, media);
        [(70, 40), (90, 40), (70, 60), (90, 60)].map(|(x, y)| image.pixel(x, y))
    }

    fn side(side: u8) -> [Option<Rgba>; 4] {
        [0, 1, 2, 3].map(|quarter| Some(color(side, quarter)))
    }

    #[test]
    fn each_side_shows_its_own_texture_the_right_way_up() {
        // top: seen looking down, +z up in the picture
        assert_eq!(seen([5.0, 7.0, 5.0], 0.0, 90.0), side(0));
        // bottom: seen looking up, -z up in the picture
        assert_eq!(seen([5.0, 3.0, 5.0], 0.0, -90.0), side(1));
        // +x, -x, +z, -z
        assert_eq!(seen([7.0, 5.0, 5.0], 90.0, 0.0), side(2));
        assert_eq!(seen([3.0, 5.0, 5.0], 270.0, 0.0), side(3));
        assert_eq!(seen([5.0, 5.0, 7.0], 180.0, 0.0), side(4));
        assert_eq!(seen([5.0, 5.0, 3.0], 0.0, 0.0), side(5));
    }

    #[test]
    fn a_missing_texture_is_a_checker() {
        let block = block(&[(at(5, 5, 5), STONE)]);
        let mesh = of_blocks(&[(at(0, 0, 0), &block)], definition);
        let camera = Camera::at(V3f {
            x: 5.0,
            y: 5.0,
            z: 3.0,
        });
        for media in [|_: &str| None, |_: &str| Some(b"broken".to_vec())] {
            let image = take(&mesh, &camera, 160, 100, SKY, media);
            let (magenta, black) = (Some([255, 0, 255, 255]), Some([0, 0, 0, 255]));
            assert_eq!(image.pixel(70, 40), magenta);
            assert_eq!(image.pixel(90, 40), black);
            assert_eq!(image.pixel(90, 60), magenta);
        }
    }
}
