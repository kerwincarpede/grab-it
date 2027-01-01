use std::{
    fs::File,
    io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom},
    path::Path,
};

use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, ImageResult, Limits, Rgb, RgbImage,
};
use moxcms::{ColorProfile, DataColorSpace, Layout, ToneReprCurve, TransformOptions};

const MAX_MEMORY: u64 = 2 * 1024 * 1024 * 1024;
const SRGB_GAMMA: u32 = 45_455;
const GAMMA_TOLERANCE: u32 = 1_000;

pub fn open(path: &Path) -> ImageResult<DynamicImage> {
    decode(ImageReader::open(path)?.with_guessed_format()?, gamma(path))
}

pub fn dimensions(path: &Path) -> ImageResult<(u32, u32)> {
    ImageReader::open(path)?
        .with_guessed_format()?
        .into_dimensions()
}

pub fn from_bytes(bytes: &[u8]) -> ImageResult<DynamicImage> {
    decode(
        ImageReader::new(Cursor::new(bytes)).with_guessed_format()?,
        png_gamma(Cursor::new(bytes)),
    )
}

pub fn from_png(bytes: &[u8]) -> ImageResult<DynamicImage> {
    decode(
        ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png),
        png_gamma(Cursor::new(bytes)),
    )
}

pub fn is_png(path: &Path) -> bool {
    ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .is_ok_and(|reader| reader.format() == Some(ImageFormat::Png))
}

pub fn for_the_page(bytes: Vec<u8>) -> ImageResult<Vec<u8>> {
    if !matches!(image::guess_format(&bytes), Ok(ImageFormat::Tiff)) {
        return Ok(bytes);
    }
    let mut png = Cursor::new(Vec::new());
    from_bytes(&bytes)?.write_to(&mut png, ImageFormat::Png)?;
    Ok(png.into_inner())
}

pub fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_MEMORY);
    limits
}

pub fn from_decoder(
    mut decoder: impl ImageDecoder,
    gamma: Option<f32>,
) -> ImageResult<DynamicImage> {
    limits().reserve(decoder.total_bytes())?;
    let profile = decoder
        .icc_profile()
        .ok()
        .flatten()
        .and_then(|icc| ColorProfile::new_from_slice(&icc).ok())
        .or_else(|| gamma.map(profile_with_gamma));
    let image = DynamicImage::from_decoder(decoder)?;
    Ok(match profile {
        Some(profile) => in_srgb(image, &profile),
        None => image,
    })
}

pub fn gamma(path: &Path) -> Option<f32> {
    png_gamma(BufReader::new(File::open(path).ok()?))
}

fn png_gamma(mut png: impl Read + Seek) -> Option<f32> {
    let mut start = [0; 8];
    png.read_exact(&mut start).ok()?;
    if start != *b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut stored = None;
    loop {
        let mut head = [0; 8];
        png.read_exact(&mut head).ok()?;
        let length = u32::from_be_bytes(head[..4].try_into().ok()?);
        let mut left = i64::from(length) + 4;
        match &head[4..] {
            b"IDAT" | b"IEND" => break,
            b"sRGB" | b"iCCP" | b"cICP" => return None,
            b"gAMA" if length == 4 => {
                let mut value = [0; 4];
                png.read_exact(&mut value).ok()?;
                stored = Some(u32::from_be_bytes(value));
                left -= 4;
            }
            _ => {}
        }
        png.seek(SeekFrom::Current(left)).ok()?;
    }
    stored
        .filter(|gamma| (10_000..=1_000_000).contains(gamma))
        .filter(|gamma| gamma.abs_diff(SRGB_GAMMA) > GAMMA_TOLERANCE)
        .map(|gamma| gamma as f32 / 100_000.0)
}

fn profile_with_gamma(gamma: f32) -> ColorProfile {
    let curve = Some(ToneReprCurve::Parametric(vec![1.0 / gamma]));
    let mut profile = ColorProfile::new_srgb();
    profile.cicp = None;
    profile.red_trc = curve.clone();
    profile.green_trc = curve.clone();
    profile.blue_trc = curve;
    profile
}

fn in_srgb(image: DynamicImage, profile: &ColorProfile) -> DynamicImage {
    let (layout, channels) = match profile.color_space {
        DataColorSpace::Rgb => (Layout::Rgba, 4),
        DataColorSpace::Gray if !image.color().has_color() => (Layout::GrayAlpha, 2),
        _ => return image,
    };
    let Ok(transform) = profile.create_transform_8bit(
        layout,
        &ColorProfile::new_srgb(),
        Layout::Rgba,
        TransformOptions::default(),
    ) else {
        return image;
    };
    let pixels = match layout {
        Layout::Rgba => image.to_rgba8().into_raw(),
        _ => image.to_luma_alpha8().into_raw(),
    };
    let mut shown = image::RgbaImage::new(image.width(), image.height());
    let row = image.width() as usize;
    let moved = pixels
        .chunks_exact(row * channels)
        .zip(shown.chunks_exact_mut(row * 4))
        .try_for_each(|(from, to)| transform.transform(from, to));
    match moved {
        Ok(()) => shown.into(),
        Err(_) => image,
    }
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

fn decode<R: BufRead + Seek>(
    mut reader: ImageReader<R>,
    gamma: Option<f32>,
) -> ImageResult<DynamicImage> {
    reader.limits(limits());
    from_decoder(reader.into_decoder()?, gamma)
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

    #[test]
    fn a_picture_opens_by_what_it_holds_whatever_its_name_says() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved from a page.png");
        for (format, png) in [
            (ImageFormat::Jpeg, false),
            (ImageFormat::WebP, false),
            (ImageFormat::Tiff, false),
            (ImageFormat::Png, true),
        ] {
            let mut file = Cursor::new(Vec::new());
            RgbImage::new(6, 4).write_to(&mut file, format).unwrap();
            let bytes = file.into_inner();
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(dimensions(&path).unwrap(), (6, 4), "{format:?}");
            assert_eq!(open(&path).unwrap().width(), 6, "{format:?}");
            assert_eq!(is_png(&path), png, "{format:?}");
            let shown = for_the_page(bytes.clone()).unwrap();
            if format == ImageFormat::Tiff {
                assert_eq!(image::guess_format(&shown).unwrap(), ImageFormat::Png);
                assert_eq!(from_png(&shown).unwrap().height(), 4);
            } else {
                assert!(shown == bytes, "{format:?}");
            }
        }
    }

    fn png_with(image: impl Into<DynamicImage>, icc: Option<Vec<u8>>) -> Vec<u8> {
        use image::ImageEncoder;
        let mut png = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
        if let Some(icc) = icc {
            encoder.set_icc_profile(icc).unwrap();
        }
        image.into().write_with_encoder(encoder).unwrap();
        png
    }

    fn with_gamma(png: &[u8], gamma: u32) -> Vec<u8> {
        let mut chunk = b"gAMA".to_vec();
        chunk.extend(gamma.to_be_bytes());
        let sum = crc(&chunk);
        let mut out = png[..33].to_vec();
        out.extend(4u32.to_be_bytes());
        out.extend(chunk);
        out.extend(sum.to_be_bytes());
        out.extend(&png[33..]);
        out
    }

    fn assert_near(found: [u8; 4], expected: [u8; 4]) {
        let near = found.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2);
        assert!(near, "{found:?}, not {expected:?}");
    }

    #[test]
    fn a_picture_with_a_colour_profile_is_read_in_the_colours_it_is_shown_in() {
        let dir = tempfile::tempdir().unwrap();
        let orange = RgbaImage::from_pixel(3, 2, image::Rgba([230, 126, 34, 200]));
        let p3 = ColorProfile::new_display_p3().encode().unwrap();
        let png = png_with(orange.clone(), Some(p3));
        let path = dir.path().join("p3.png");
        std::fs::write(&path, &png).unwrap();
        for read in [open(&path), from_bytes(&png), from_png(&png)] {
            assert_near(
                read.unwrap().into_rgba8().get_pixel(2, 1).0,
                [246, 119, 0, 200],
            );
        }

        let srgb = ColorProfile::new_srgb().encode().unwrap();
        for icc in [None, Some(srgb), Some(b"not a profile".to_vec())] {
            let same = from_png(&png_with(orange.clone(), icc)).unwrap();
            assert_near(same.into_rgba8().get_pixel(0, 0).0, [230, 126, 34, 200]);
        }
    }

    #[test]
    fn a_grey_picture_keeps_its_profile_too() {
        let grey = image::GrayImage::from_pixel(2, 2, image::Luma([128]));
        let linear = ColorProfile::new_gray_with_gamma(1.0).encode().unwrap();
        let read = from_png(&png_with(grey, Some(linear))).unwrap();
        assert_near(read.into_rgba8().get_pixel(1, 1).0, [188, 188, 188, 255]);
    }

    #[test]
    fn a_png_with_a_gamma_value_is_read_as_it_is_shown() {
        let grey = RgbaImage::from_pixel(2, 2, image::Rgba([128, 0, 255, 255]));
        let png = png_with(grey, None);
        let read = |gamma| {
            let image = from_png(&with_gamma(&png, gamma)).unwrap();
            image.into_rgba8().get_pixel(0, 0).0
        };
        assert_near(read(100_000), [188, 0, 255, 255]);
        assert_eq!(read(SRGB_GAMMA), [128, 0, 255, 255]);
        assert_eq!(read(0), [128, 0, 255, 255]);
    }
}
