use std::{
    io::{BufRead, Cursor, Seek},
    path::Path,
};

use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, ImageResult, Limits, Rgb, RgbImage,
};

const MAX_MEMORY: u64 = 2 * 1024 * 1024 * 1024;

pub fn open(path: &Path) -> ImageResult<DynamicImage> {
    decode(ImageReader::open(path)?)
}

pub fn dimensions(path: &Path) -> ImageResult<(u32, u32)> {
    ImageReader::open(path)?.into_dimensions()
}

pub fn from_bytes(bytes: &[u8]) -> ImageResult<DynamicImage> {
    decode(ImageReader::new(Cursor::new(bytes)).with_guessed_format()?)
}

pub fn from_png(bytes: &[u8]) -> ImageResult<DynamicImage> {
    decode(ImageReader::with_format(
        Cursor::new(bytes),
        ImageFormat::Png,
    ))
}

pub fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_MEMORY);
    limits
}

pub fn from_decoder(decoder: impl ImageDecoder) -> ImageResult<DynamicImage> {
    limits().reserve(decoder.total_bytes())?;
    DynamicImage::from_decoder(decoder)
}

pub fn on_white(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let rgba = image.to_rgba8();
    let over_white = |colour: u8, alpha: u8| {
        let (colour, alpha) = (u32::from(colour), u32::from(alpha));
        ((colour * alpha + 255 * (255 - alpha) + 127) / 255) as u8
    };
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [red, green, blue, alpha] = rgba.get_pixel(x, y).0;
        Rgb([red, green, blue].map(|colour| over_white(colour, alpha)))
    })
}

fn decode<R: BufRead + Seek>(mut reader: ImageReader<R>) -> ImageResult<DynamicImage> {
    reader.limits(limits());
    reader.decode()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{ImageError, RgbaImage};

    fn crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
            })
        })
    }

    pub(crate) fn png_claiming(width: u32, height: u32) -> Vec<u8> {
        let mut png = Cursor::new(Vec::new());
        RgbaImage::new(2, 2)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let mut png = png.into_inner();
        png[16..20].copy_from_slice(&width.to_be_bytes());
        png[20..24].copy_from_slice(&height.to_be_bytes());
        let sum = crc(&png[12..29]);
        png[29..33].copy_from_slice(&sum.to_be_bytes());
        png
    }

    #[test]
    fn the_longest_capture_of_a_wide_screen_is_within_the_limit_and_a_huge_claim_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.png");
        for (size, refused) in [
            ((5120, 30_000), false),
            ((7680, 30_000), false),
            ((60_000, 60_000), true),
        ] {
            let png = png_claiming(size.0, size.1);
            std::fs::write(&path, &png).unwrap();
            assert_eq!(dimensions(&path).unwrap(), size);
            for read in [open(&path), from_png(&png)] {
                let err = read.expect_err("the file holds four pixels");
                assert_eq!(matches!(err, ImageError::Limits(_)), refused, "{err}");
            }
        }
    }
}
