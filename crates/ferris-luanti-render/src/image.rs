//! Pictures and textures.

/// The most pixels a picture may have. Textures come from servers, so a size
/// is not trusted.
pub const MAX_PIXELS: u64 = 4096 * 4096;

/// Red, green, blue and alpha.
pub type Rgba = [u8; 4];

/// A picture: rows of pixels from the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    pixels: Vec<Rgba>,
}

/// A file that is not a picture to be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    /// Not a PNG file that can be read.
    Unreadable(String),
    /// No pixels, or more than [`MAX_PIXELS`].
    Size {
        /// The width it says it has.
        width: u32,
        /// The height it says it has.
        height: u32,
    },
}

impl Image {
    /// A picture of one color.
    pub fn new(width: u32, height: u32, color: Rgba) -> Self {
        Self {
            width,
            height,
            pixels: vec![color; (width as usize) * (height as usize)],
        }
    }

    /// Its width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Its height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Its pixels as bytes: red, green, blue and alpha of each, row after
    /// row from the top.
    pub fn bytes(&self) -> &[u8] {
        self.pixels.as_flattened()
    }

    /// The pixel `x` from the left and `y` from the top, if there is one.
    pub fn pixel(&self, x: u32, y: u32) -> Option<Rgba> {
        self.index(x, y).map(|i| self.pixels[i])
    }

    /// Changes a pixel. Outside the picture nothing happens.
    pub fn set_pixel(&mut self, x: u32, y: u32, color: Rgba) {
        if let Some(i) = self.index(x, y) {
            self.pixels[i] = color;
        }
    }

    fn index(&self, x: u32, y: u32) -> Option<usize> {
        (x < self.width && y < self.height).then(|| y as usize * self.width as usize + x as usize)
    }

    /// Reads a PNG file of any color type and depth.
    pub fn from_png(file: &[u8]) -> Result<Self, ImageError> {
        let unreadable = |e: png::DecodingError| ImageError::Unreadable(e.to_string());
        let mut decoder = png::Decoder::new(std::io::Cursor::new(file));
        // palettes and low depths become bytes, and 16 bits become 8
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let header = decoder.read_header_info().map_err(unreadable)?;
        let (width, height) = (header.width, header.height);
        let size = ImageError::Size { width, height };
        if u64::from(width) * u64::from(height) > MAX_PIXELS || width == 0 || height == 0 {
            return Err(size);
        }
        let mut reader = decoder.read_info().map_err(unreadable)?;
        let mut data = vec![0; reader.output_buffer_size().ok_or(size)?];
        let frame = reader.next_frame(&mut data).map_err(unreadable)?;
        let data = &data[..frame.buffer_size()];
        let pixels = match frame.color_type {
            png::ColorType::Rgba => data.as_chunks().0.to_vec(),
            png::ColorType::Rgb => data
                .as_chunks()
                .0
                .iter()
                .map(|&[r, g, b]| [r, g, b, 255])
                .collect(),
            png::ColorType::GrayscaleAlpha => data
                .as_chunks()
                .0
                .iter()
                .map(|&[v, a]| [v, v, v, a])
                .collect(),
            png::ColorType::Grayscale => data.iter().map(|&v| [v, v, v, 255]).collect(),
            png::ColorType::Indexed => {
                return Err(ImageError::Unreadable("a palette was not expanded".into()));
            }
        };
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// This picture as a PNG file.
    pub fn to_png(&self) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        // writing to memory fails only for a picture without pixels, which
        // has no PNG file
        let written = encoder.write_header().and_then(|mut writer| {
            writer.write_image_data(self.pixels.as_flattened())?;
            writer.finish()
        });
        if written.is_err() {
            file.clear();
        }
        file
    }
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(why) => write!(f, "not a PNG file that can be read: {why}"),
            Self::Size { width, height } => {
                write!(f, "a picture of {width} by {height} pixels")
            }
        }
    }
}

impl std::error::Error for ImageError {}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// A PNG file as other programs write them.
    fn png_file(
        width: u32,
        height: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<&[u8]>,
        data: &[u8],
    ) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, width, height);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if let Some(palette) = palette {
            encoder.set_palette(palette.to_vec());
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        file
    }

    #[test]
    fn a_picture_comes_back_from_png_as_it_was() {
        let mut image = Image::new(3, 2, [1, 2, 3, 4]);
        image.set_pixel(2, 1, [9, 8, 7, 255]);
        assert_eq!(Image::from_png(&image.to_png()), Ok(image));
    }

    #[test]
    fn a_picture_without_alpha_is_opaque() {
        use png::{BitDepth::Eight, ColorType};
        let file = png_file(1, 1, ColorType::Rgb, Eight, None, &[10, 20, 30]);
        let image = Image::from_png(&file).unwrap();
        assert_eq!(image.pixel(0, 0), Some([10, 20, 30, 255]));
    }

    #[test]
    fn gray_pictures_are_read() {
        use png::{BitDepth::Eight, ColorType};
        let file = png_file(1, 1, ColorType::Grayscale, Eight, None, &[40]);
        assert_eq!(
            Image::from_png(&file).unwrap().pixel(0, 0),
            Some([40, 40, 40, 255])
        );
        let file = png_file(1, 1, ColorType::GrayscaleAlpha, Eight, None, &[40, 50]);
        assert_eq!(
            Image::from_png(&file).unwrap().pixel(0, 0),
            Some([40, 40, 40, 50])
        );
    }

    #[test]
    fn palettes_and_other_depths_are_read() {
        use png::{BitDepth, ColorType};
        // two pixels of four bits each: colors 1 and 0
        let palette = [0, 0, 0, 200, 100, 50];
        let file = png_file(
            2,
            1,
            ColorType::Indexed,
            BitDepth::Four,
            Some(&palette),
            &[0x10],
        );
        let image = Image::from_png(&file).unwrap();
        assert_eq!(image.pixel(0, 0), Some([200, 100, 50, 255]));
        assert_eq!(image.pixel(1, 0), Some([0, 0, 0, 255]));
        let file = png_file(
            1,
            1,
            ColorType::Rgb,
            BitDepth::Sixteen,
            None,
            &[10, 0, 20, 0, 30, 0],
        );
        assert_eq!(
            Image::from_png(&file).unwrap().pixel(0, 0),
            Some([10, 20, 30, 255])
        );
    }

    #[test]
    fn a_huge_picture_is_refused_before_it_is_read() {
        // only the header of a 100000 by 100000 picture
        let mut file = Vec::new();
        let encoder = png::Encoder::new(&mut file, 100_000, 100_000);
        drop(encoder.write_header().unwrap());
        assert_eq!(
            Image::from_png(&file),
            Err(ImageError::Size {
                width: 100_000,
                height: 100_000
            })
        );
    }

    #[test]
    fn what_is_no_png_is_an_error() {
        assert!(matches!(
            Image::from_png(b"not a picture"),
            Err(ImageError::Unreadable(_))
        ));
    }
}
