use image::RgbImage;

#[cfg(any(target_os = "windows", test))]
use crate::capture::Rect;
use crate::ocr::OcrLine;

#[cfg(any(target_os = "windows", test))]
fn reading_order(mut lines: Vec<OcrLine>) -> Vec<OcrLine> {
    lines.sort_by_key(|line| (line.rect.y, line.rect.x));
    let mut ordered = Vec::with_capacity(lines.len());
    let mut rest = lines.into_iter().peekable();
    while let Some(first) = rest.next() {
        let bottom = i64::from(first.rect.y) + i64::from(first.rect.height);
        let mut row = vec![first];
        while let Some(next) = rest
            .next_if(|line| 2 * i64::from(line.rect.y) + i64::from(line.rect.height) < 2 * bottom)
        {
            row.push(next);
        }
        row.sort_by_key(|line| line.rect.x);
        ordered.extend(row);
    }
    ordered
}

#[cfg(target_os = "windows")]
pub fn is_available() -> bool {
    win::is_available()
}

#[cfg(not(target_os = "windows"))]
pub fn is_available() -> bool {
    false
}

#[cfg(target_os = "windows")]
pub fn read(image: &RgbImage) -> Option<Result<Vec<OcrLine>, String>> {
    win::read(image)
}

#[cfg(not(target_os = "windows"))]
pub fn read(_image: &RgbImage) -> Option<Result<Vec<OcrLine>, String>> {
    None
}

#[cfg(any(target_os = "windows", test))]
fn keep_line(text: &str) -> bool {
    text.chars().count() > 1
}

#[cfg(any(target_os = "windows", test))]
fn pixel_rect((x, y, width, height): (f32, f32, f32, f32), (w, h): (u32, u32)) -> Rect {
    let (w, h) = (f64::from(w), f64::from(h));
    let (x, y) = (f64::from(x), f64::from(y));
    let (width, height) = (f64::from(width), f64::from(height));
    let left = x.floor().clamp(0.0, w);
    let right = (x + width).ceil().clamp(0.0, w);
    let top = y.floor().clamp(0.0, h);
    let bottom = (y + height).ceil().clamp(0.0, h);
    Rect {
        x: left as i32,
        y: top as i32,
        width: (right - left).max(0.0) as u32,
        height: (bottom - top).max(0.0) as u32,
    }
}

#[cfg(any(target_os = "windows", test))]
fn union(boxes: &[(f32, f32, f32, f32)]) -> Option<(f32, f32, f32, f32)> {
    let (first, rest) = boxes.split_first()?;
    let (mut left, mut top) = (first.0, first.1);
    let (mut right, mut bottom) = (first.0 + first.2, first.1 + first.3);
    for &(x, y, width, height) in rest {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + width);
        bottom = bottom.max(y + height);
    }
    Some((left, top, right - left, bottom - top))
}

#[cfg(target_os = "windows")]
mod win {
    use image::RgbImage;
    use windows::{
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };

    use super::{keep_line, pixel_rect, reading_order, union};
    use crate::{
        ocr::{OcrLine, OcrWord},
        ocr_tiles::{line_text, merge_tiles, tile_lines, tiles},
    };

    pub fn is_available() -> bool {
        OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
    }

    pub fn read(image: &RgbImage) -> Option<Result<Vec<OcrLine>, String>> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
        Some(recognize(&engine, image).map_err(|err| err.message()))
    }

    fn bitmap(image: &RgbImage) -> windows::core::Result<SoftwareBitmap> {
        let (width, height) = image.dimensions();
        let mut bgra = Vec::with_capacity(image.as_raw().len() / 3 * 4);
        for pixel in image.pixels() {
            let [r, g, b] = pixel.0;
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
        let writer = DataWriter::new()?;
        writer.WriteBytes(&bgra)?;
        let buffer = writer.DetachBuffer()?;
        let side = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
        SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            side(width),
            side(height),
        )
    }

    fn recognize(engine: &OcrEngine, image: &RgbImage) -> windows::core::Result<Vec<OcrLine>> {
        let max = OcrEngine::MaxImageDimension()?;
        let tiles = tiles(image.dimensions(), (max, max));
        if let [_] = tiles.as_slice() {
            return recognize_one(engine, image);
        }
        let mut lines = Vec::new();
        for tile in &tiles {
            let part = tile.crop(image);
            let read = recognize_one(engine, &part)?;
            lines.extend(tile_lines(read, tile));
        }
        Ok(reading_order(merge_tiles(lines)))
    }

    fn recognize_one(engine: &OcrEngine, image: &RgbImage) -> windows::core::Result<Vec<OcrLine>> {
        let size = image.dimensions();
        let result = engine.RecognizeAsync(&bitmap(image)?)?.get()?;

        let mut lines = Vec::new();
        for line in &result.Lines()? {
            let mut boxes = Vec::new();
            let mut words = Vec::new();
            for word in &line.Words()? {
                let rect = word.BoundingRect()?;
                let found = (rect.X, rect.Y, rect.Width, rect.Height);
                boxes.push(found);
                words.push(OcrWord {
                    text: word.Text()?.to_string_lossy(),
                    rect: pixel_rect(found, size),
                });
            }
            let text = line_text(&words);
            if !keep_line(&text) {
                continue;
            }
            let Some(line_box) = union(&boxes) else {
                continue;
            };
            lines.push(OcrLine {
                text,
                rect: pixel_rect(line_box, size),
                words,
            });
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_tiles::tests::boxed;

    #[test]
    fn a_box_inside_the_image_is_unchanged() {
        assert_eq!(
            pixel_rect((10.0, 20.0, 30.0, 40.0), (640, 160)),
            Rect {
                x: 10,
                y: 20,
                width: 30,
                height: 40,
            }
        );
    }

    #[test]
    fn a_box_grows_to_whole_pixels() {
        assert_eq!(
            pixel_rect((1.2, 2.8, 3.1, 4.1), (100, 100)),
            Rect {
                x: 1,
                y: 2,
                width: 4,
                height: 5,
            }
        );
    }

    #[test]
    fn a_box_past_the_edges_is_clipped_to_the_image() {
        assert_eq!(
            pixel_rect((-10.0, -5.0, 200.0, 100.0), (100, 50)),
            Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 50,
            }
        );
        let outside = pixel_rect((150.0, 10.0, 20.0, 10.0), (100, 50));
        assert_eq!((outside.x, outside.width), (100, 0));
    }

    #[test]
    fn a_malformed_box_is_empty() {
        let nan = pixel_rect((f32::NAN, 0.0, 5.0, 5.0), (100, 100));
        assert_eq!(nan.width, 0);
        let negative = pixel_rect((10.0, 10.0, -5.0, -5.0), (100, 100));
        assert_eq!((negative.width, negative.height), (0, 0));
    }

    #[test]
    fn a_line_box_covers_its_words() {
        assert_eq!(
            union(&[(10.0, 20.0, 30.0, 10.0), (50.0, 18.0, 20.0, 14.0)]),
            Some((10.0, 18.0, 60.0, 14.0))
        );
        assert_eq!(
            union(&[(15.0, 25.0, 10.0, 12.0)]),
            Some((15.0, 25.0, 10.0, 12.0))
        );
        assert_eq!(union(&[]), None);
    }

    #[test]
    fn single_characters_are_dropped() {
        assert!(!keep_line(""));
        assert!(!keep_line("x"));
        assert!(!keep_line("é"));
        assert!(keep_line("OK"));
        assert!(keep_line("éé"));
        assert!(keep_line("Newest"));
    }

    #[test]
    fn lines_on_one_row_read_left_to_right() {
        let lines = vec![
            boxed("right", 300, 10, 50, 20),
            boxed("below", 0, 40, 50, 20),
            boxed("left", 0, 12, 50, 20),
        ];
        let text: Vec<String> = reading_order(lines)
            .into_iter()
            .map(|line| line.text)
            .collect();
        assert_eq!(text, ["left", "right", "below"]);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn non_windows_gives_none() {
        let blank = RgbImage::from_pixel(16, 16, image::Rgb([255, 255, 255]));
        assert!(read(&blank).is_none());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_reads_the_fixture_word() {
        use crate::ocr::{lines_text, tests::FIXTURE_WORD, tests::fixture_png};
        let image = image::open(fixture_png()).unwrap().into_rgb8();
        let Some(read) = read(&image) else {
            return;
        };
        let lines = read.unwrap();
        let text = lines_text(&lines);
        assert!(
            text.to_lowercase().contains(FIXTURE_WORD),
            "Windows OCR read {text:?}"
        );
        let (width, height) = image.dimensions();
        let word = lines
            .iter()
            .flat_map(|line| &line.words)
            .find(|word| word.text.to_lowercase() == FIXTURE_WORD)
            .unwrap_or_else(|| panic!("no word {FIXTURE_WORD:?} in {lines:?}"));
        let rect = word.rect;
        assert!(rect.width > 0 && rect.height > 0, "{rect:?}");
        assert!(rect.x.unsigned_abs() + rect.width <= width, "{rect:?}");
        assert!(rect.y.unsigned_abs() + rect.height <= height, "{rect:?}");
        let middle_y = rect.y.unsigned_abs() + rect.height / 2;
        assert!(
            middle_y > height / 4 && middle_y < height * 3 / 4,
            "{rect:?}"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_reads_text_across_a_wide_image_once() {
        use crate::ocr::tests::{FIXTURE_WORD, fixture_png};
        let Ok(max) = windows::Media::Ocr::OcrEngine::MaxImageDimension() else {
            return;
        };
        let fixture = image::open(fixture_png()).unwrap().into_rgb8();
        if max < fixture.width() * 2 {
            return;
        }
        let width = max * 2 + 400;
        let mut wide = RgbImage::from_pixel(width, 400, image::Rgb([255, 255, 255]));
        let tiles = crate::ocr_tiles::tiles((width, 400), (max, max));
        let seam = (tiles[0].rect.width + tiles[1].rect.x.unsigned_abs()) / 2;
        for x in [
            200,
            seam - fixture.width() / 2,
            width - fixture.width() - 200,
        ] {
            image::imageops::overlay(&mut wide, &fixture, i64::from(x), 120);
        }
        let Some(read) = read(&wide) else {
            return;
        };
        let lines = read.unwrap();
        let found = lines
            .iter()
            .flat_map(|line| &line.words)
            .filter(|word| word.text.to_lowercase() == FIXTURE_WORD)
            .count();
        assert_eq!(found, 3, "{lines:?}");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_finds_no_text_in_a_blank_image() {
        let blank = RgbImage::from_pixel(200, 80, image::Rgb([255, 255, 255]));
        if let Some(read) = read(&blank) {
            assert_eq!(read.unwrap(), vec![]);
        }
    }
}
