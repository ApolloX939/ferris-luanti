//! A picture of a mesh.

use ferris_luanti_proto::content::AlphaMode;
use ferris_luanti_proto::wire::V3f;

use crate::camera::{Camera, DEFAULT_FOV};
use crate::canvas::Canvas;
use crate::image::{Image, Rgba};
use crate::scene::{Face, Frame, Mesh};
use crate::texture;

/// Draws `mesh` as `camera` sees it, over the color `sky`. `media` gives the
/// file of an image name, from which the textures are made
/// ([`texture::make`]); an image it does not give, or that cannot be read, is
/// drawn as a magenta and black checker.
pub fn take(
    mesh: &Mesh,
    camera: &Camera,
    width: u32,
    height: u32,
    sky: Rgba,
    media: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Image {
    draw(Canvas::new(camera, width, height, sky), mesh, media)
}

/// Draws the mesh of a held item ([`of_held_item`](crate::scene::of_held_item))
/// over a picture of what is seen.
pub fn held(image: &mut Image, mesh: &Mesh, media: impl FnMut(&str) -> Option<Vec<u8>>) {
    let mut camera = Camera::at(V3f::default());
    // Luanti sees it with a view of its own, 72 degrees up and down whatever
    // the picture's shape: this undoes what a narrow picture adds
    let aspect = image.width() as f32 / image.height() as f32;
    camera.fov = DEFAULT_FOV / (1.6 / aspect).sqrt().clamp(1.0, 1.4);
    let under = std::mem::replace(image, Image::new(0, 0, [0; 4]));
    *image = draw(Canvas::over(&camera, under), mesh, media);
}

/// The picture each of [`Mesh::textures`] shows, made from the files `media`
/// gives, as [`take`] draws them.
pub fn textures(mesh: &Mesh, mut media: impl FnMut(&str) -> Option<Vec<u8>>) -> Vec<Image> {
    mesh.textures
        .iter()
        .map(|t| {
            let image = texture::make(&t.name, &mut media).unwrap_or_else(texture::missing);
            first_frame(image, t.frame)
        })
        .collect()
}

/// Draws the faces of `mesh` on `canvas`.
fn draw(mut canvas: Canvas, mesh: &Mesh, media: impl FnMut(&str) -> Option<Vec<u8>>) -> Image {
    let textures = textures(mesh, media);
    // what is seen through goes last, the farthest first
    let projection = canvas.projection();
    let distance = |face: &Face| {
        let seen = face.corners.map(|c| projection.view(c.position));
        let middle: [f32; 3] =
            std::array::from_fn(|a| seen.iter().map(|c| c[a]).sum::<f32>() / 4.0);
        middle.iter().map(|v| v * v).sum::<f32>()
    };
    let (mut through, solid): (Vec<&Face>, Vec<&Face>) = mesh
        .faces
        .iter()
        .partition(|face| face.alpha == AlphaMode::Blend);
    through.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
    for face in solid.into_iter().chain(through) {
        let Some(texture) = textures.get(face.texture) else {
            continue;
        };
        let [mut a, mut b, mut c, mut d] = face.corners;
        if face.other_diagonal {
            [a, b, c, d] = [b, c, d, a];
        }
        canvas.triangle([a, b, c], texture, face.backface_culling, face.alpha);
        canvas.triangle([a, c, d], texture, face.backface_culling, face.alpha);
    }
    canvas.into_image()
}

/// The first frame of an animated texture.
fn first_frame(image: Image, frame: Frame) -> Image {
    let (width, height) = (image.width(), image.height());
    match frame {
        Frame::Whole => image,
        Frame::Tall(across, down) => {
            let one = u64::from(width) * u64::from(down) / u64::from(across.max(1));
            texture::crop(
                &image,
                [0, 0],
                [width, one.clamp(1, u64::from(height)) as u32],
            )
        }
        Frame::Sheet(across, down) => {
            let size = [
                (width / u32::from(across.max(1))).max(1),
                (height / u32::from(down.max(1))).max(1),
            ];
            texture::crop(&image, [0, 0], size)
        }
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::wire::V3f;

    use super::*;

    use crate::canvas::Vertex;
    use crate::scene::tests::{STONE, at, block, definition};
    use crate::scene::{Light, Texture, of_blocks};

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

    /// The faces of a stone at 5, 5, 5, without shading, so that a pixel has
    /// its texture's own color.
    fn lone_stone() -> Mesh {
        let block = block(&[(at(5, 5, 5), STONE)]);
        let mut mesh = of_blocks(
            &[(at(0, 0, 0), &block)],
            definition,
            &mut |_| None,
            Light::Full,
        );
        for face in &mut mesh.faces {
            for corner in &mut face.corners {
                corner.color = [1.0; 3];
            }
        }
        mesh
    }

    /// The colors of the four quarters of the face a camera two nodes from a
    /// stone at 5, 5, 5 sees.
    fn seen(position: [f32; 3], yaw: f32, pitch: f32) -> [Option<Rgba>; 4] {
        let mesh = lone_stone();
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
        let mesh = lone_stone();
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

    #[test]
    fn only_the_first_frame_of_an_animation_is_shown() {
        const RED: Rgba = [255, 0, 0, 255];
        // red in the top half, and in the top left quarter
        let mut tall = Image::new(2, 4, [0, 255, 0, 255]);
        let mut sheet = Image::new(4, 4, [0, 255, 0, 255]);
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            tall.set_pixel(x, y, RED);
            sheet.set_pixel(x, y, RED);
        }
        for (frame, picture) in [(Frame::Tall(1, 1), tall), (Frame::Sheet(2, 2), sheet)] {
            let mut mesh = lone_stone();
            for texture in &mut mesh.textures {
                texture.frame = frame;
            }
            let camera = Camera::at(V3f {
                x: 5.0,
                y: 5.0,
                z: 3.0,
            });
            let image = take(&mesh, &camera, 160, 100, SKY, |_| Some(picture.to_png()));
            for at in [(70, 40), (90, 40), (70, 60), (90, 60)] {
                assert_eq!(image.pixel(at.0, at.1), Some(RED), "{frame:?}");
            }
        }
    }

    #[test]
    fn see_through_faces_are_drawn_last_and_farthest_first() {
        let square = |ahead: f32| {
            let c = |x: f32, y: f32| Vertex {
                position: V3f { x, y, z: ahead },
                uv: [0.0, 0.0],
                color: [1.0; 3],
            };
            [c(-9.0, 9.0), c(9.0, 9.0), c(9.0, -9.0), c(-9.0, -9.0)]
        };
        let face = |ahead: f32, texture: usize, alpha: AlphaMode| Face {
            corners: square(ahead),
            texture,
            backface_culling: true,
            alpha,
            other_diagonal: false,
        };
        let texture = |name: &str| Texture {
            name: name.to_string(),
            frame: Frame::Whole,
        };
        // nearest first: red over green over blue
        let mesh = Mesh {
            textures: vec![texture("red"), texture("green"), texture("blue")],
            faces: vec![
                face(2.0, 0, AlphaMode::Blend),
                face(3.0, 1, AlphaMode::Blend),
                face(4.0, 2, AlphaMode::Opaque),
            ],
        };
        let media = |name: &str| {
            let color = match name {
                "red" => [255, 0, 0, 128],
                "green" => [0, 255, 0, 128],
                _ => [0, 0, 255, 255],
            };
            Some(Image::new(1, 1, color).to_png())
        };
        let camera = Camera::at(V3f {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        let image = take(&mesh, &camera, 16, 10, SKY, media);
        assert_eq!(image.pixel(8, 5), Some([128, 64, 63, 255]));
    }
}
