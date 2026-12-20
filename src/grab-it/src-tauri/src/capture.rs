//! Saving captures: file naming, cropping, scale conversion, stitching and
//! the `meta.json` sidecar. Everything here is platform independent; the
//! screen grabbing itself lives in `screen.rs` and `portal.rs`.

use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local};
use image::{ImageEncoder, RgbaImage, codecs::png::PngEncoder, imageops};
use serde::{Deserialize, Serialize};

use crate::media::SaveDestination;

pub use crate::pointer::CapturedPointer;

pub const ORIGINALS_DIR: &str = "originals";
pub const META_SUFFIX: &str = ".meta.json";
pub const ANNOTATIONS_SUFFIX: &str = ".annotations.json";
/// The folder beside a capture holding images added to it in the editor.
pub const ASSETS_SUFFIX: &str = ".assets";

/// What the user asked to capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CaptureMode {
    Region,
    Window,
    /// Every monitor, stitched into one image.
    Screen,
    /// A single monitor.
    Monitor,
}

/// A rectangle in some pixel space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A rectangle in CSS pixels of an overlay window, as the frontend sends it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct CssRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Converts a selection in an overlay's CSS pixels into image pixels.
///
/// `scale` is image pixels per CSS pixel: the monitor's scale factor, or
/// better the frozen image width over the overlay's viewport width, which
/// stays right when monitors have different scale factors. The edges are
/// rounded outwards and the result is clipped to the image, so it may be
/// empty (`None`).
pub fn css_to_image_rect(rect: CssRect, scale: f64, image_size: (u32, u32)) -> Option<Rect> {
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    let (x0, x1) = ordered(rect.x, rect.x + rect.width);
    let (y0, y1) = ordered(rect.y, rect.y + rect.height);
    let left = (x0 * scale).floor().max(0.0);
    let top = (y0 * scale).floor().max(0.0);
    let right = (x1 * scale).ceil().min(f64::from(image_size.0));
    let bottom = (y1 * scale).ceil().min(f64::from(image_size.1));
    if right <= left || bottom <= top {
        return None;
    }
    Some(Rect {
        x: left as i32,
        y: top as i32,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

fn ordered(a: f64, b: f64) -> (f64, f64) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The scale between a frozen image and the overlay showing it.
pub fn image_scale(image_width: u32, viewport_width: f64, fallback: f64) -> f64 {
    if viewport_width.is_finite() && viewport_width > 0.0 && image_width > 0 {
        f64::from(image_width) / viewport_width
    } else {
        fallback
    }
}

/// Intersects `rect` with an image of `size`. `None` when nothing is left.
pub fn clip_rect(rect: Rect, size: (u32, u32)) -> Option<Rect> {
    let left = i64::from(rect.x).max(0);
    let top = i64::from(rect.y).max(0);
    let right = (i64::from(rect.x) + i64::from(rect.width)).min(i64::from(size.0));
    let bottom = (i64::from(rect.y) + i64::from(rect.height)).min(i64::from(size.1));
    if right <= left || bottom <= top {
        return None;
    }
    Some(Rect {
        x: left as i32,
        y: top as i32,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

/// Copies `rect` out of `image`, clipped to its bounds.
pub fn crop(image: &RgbaImage, rect: Rect) -> Option<RgbaImage> {
    let rect = clip_rect(rect, image.dimensions())?;
    let src_stride = image.width() as usize * 4;
    let dst_stride = rect.width as usize * 4;
    let x_offset = rect.x as usize * 4;
    let src = image.as_raw();
    let mut out = Vec::with_capacity(dst_stride * rect.height as usize);
    for row in 0..rect.height as usize {
        let start = (rect.y as usize + row) * src_stride + x_offset;
        out.extend_from_slice(&src[start..start + dst_stride]);
    }
    RgbaImage::from_raw(rect.width, rect.height, out)
}

/// Screen pixels as Windows hands them over (blue, green, red, then a byte
/// GDI leaves unset) in the order and with the full opacity a capture is
/// kept in.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = bgra.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    rgba
}

/// One monitor's image and where the monitor sits on the desktop, in the
/// coordinate space the platform reports monitor positions in.
pub struct Tile<'a> {
    pub x: i32,
    pub y: i32,
    /// Monitor size in desktop coordinates. On macOS these are points, so
    /// the image can be larger than this.
    pub width: u32,
    pub height: u32,
    pub image: &'a RgbaImage,
}

/// The editor scale for a stitched capture. macOS draws every tile at
/// the highest density. Elsewhere tiles keep their physical pixels, so a
/// mixed-scale desktop opens at one image pixel per point.
pub(crate) fn stitched_scale(mut scales: impl Iterator<Item = f64>) -> Option<f64> {
    let first = scales.next()?;
    if cfg!(target_os = "macos") {
        Some(scales.fold(first, f64::max))
    } else if scales.all(|scale| scale == first) {
        Some(first)
    } else {
        Some(1.0)
    }
}

/// Where each tile lands in the stitched image, and the image's size.
///
/// The output uses the densest monitor's pixels per desktop unit, so no
/// monitor loses detail; less dense monitors are scaled up.
pub fn stitch_layout(tiles: &[Tile<'_>]) -> Option<((u32, u32), Vec<Rect>)> {
    let min_x = tiles.iter().map(|t| t.x).min()?;
    let min_y = tiles.iter().map(|t| t.y).min()?;
    let max_x = tiles.iter().map(|t| t.x + t.width as i32).max()?;
    let max_y = tiles.iter().map(|t| t.y + t.height as i32).max()?;
    let density = tiles
        .iter()
        .filter(|t| t.width > 0)
        .map(|t| f64::from(t.image.width()) / f64::from(t.width))
        .fold(1.0_f64, f64::max);
    let px = |v: i32| (f64::from(v) * density).round() as i32;
    let size = (px(max_x - min_x) as u32, px(max_y - min_y) as u32);
    let places = tiles
        .iter()
        .map(|t| Rect {
            x: px(t.x - min_x),
            y: px(t.y - min_y),
            width: px(t.width as i32) as u32,
            height: px(t.height as i32) as u32,
        })
        .collect();
    Some((size, places))
}

/// Copies `src` into `dst` at `(x, y)` row by row, clipping to `dst`'s bounds.
fn blit_rgba(dst: &mut RgbaImage, src: &RgbaImage, x: i32, y: i32) {
    let (dst_w, dst_h) = (i64::from(dst.width()), i64::from(dst.height()));
    let (src_w, src_h) = (i64::from(src.width()), i64::from(src.height()));
    let (x0, y0) = (i64::from(x), i64::from(y));
    let start_x = x0.max(0);
    let start_y = y0.max(0);
    let end_x = (x0 + src_w).min(dst_w);
    let end_y = (y0 + src_h).min(dst_h);
    if end_x <= start_x || end_y <= start_y {
        return;
    }
    let copy_bytes = (end_x - start_x) as usize * 4;
    let src_x_off = (start_x - x0) as usize * 4;
    let dst_x_off = start_x as usize * 4;
    let src_stride = src.width() as usize * 4;
    let dst_stride = dst.width() as usize * 4;
    let src_raw = src.as_raw();
    let dst_raw = dst.as_mut();
    for row in 0..(end_y - start_y) as usize {
        let sy = (start_y - y0) as usize + row;
        let dy = start_y as usize + row;
        let s = sy * src_stride + src_x_off;
        let d = dy * dst_stride + dst_x_off;
        dst_raw[d..d + copy_bytes].copy_from_slice(&src_raw[s..s + copy_bytes]);
    }
}

/// Joins every monitor's image into one, following the desktop layout.
/// Gaps between monitors stay transparent.
pub fn stitch(tiles: &[Tile<'_>]) -> Option<RgbaImage> {
    let (size, places) = stitch_layout(tiles)?;
    let out_size = (size.0.max(1), size.1.max(1));
    if tiles.len() == 1 {
        let tile = &tiles[0];
        let place = places[0];
        if place.x == 0
            && place.y == 0
            && tile.image.dimensions() == out_size
            && (place.width, place.height) == out_size
        {
            return Some(tile.image.clone());
        }
    }
    // Fast path for side-by-side monitors of identical height covering the full
    // width without gaps: stream rows directly into a fresh Vec without
    // zero-filling the entire combined canvas first.
    if tiles.len() > 1
        && tiles.iter().zip(&places).all(|(tile, place)| {
            place.y == 0
                && place.height == out_size.1
                && tile.image.dimensions() == (place.width, place.height)
        })
    {
        let mut ordered: Vec<(i32, &RgbaImage)> = places
            .iter()
            .zip(tiles)
            .map(|(place, tile)| (place.x, tile.image))
            .collect();
        ordered.sort_by_key(|(x, _)| *x);
        let mut cursor = 0i32;
        let contiguous = ordered.iter().all(|(x, image)| {
            let ok = *x == cursor;
            cursor = cursor.saturating_add(image.width() as i32);
            ok
        }) && cursor as u32 == out_size.0;
        if contiguous {
            let mut out = Vec::with_capacity(out_size.0 as usize * out_size.1 as usize * 4);
            for row in 0..out_size.1 as usize {
                for (_, image) in &ordered {
                    let stride = image.width() as usize * 4;
                    let start = row * stride;
                    out.extend_from_slice(&image.as_raw()[start..start + stride]);
                }
            }
            return RgbaImage::from_raw(out_size.0, out_size.1, out);
        }
    }
    let mut out = RgbaImage::new(out_size.0, out_size.1);
    for (tile, place) in tiles.iter().zip(places) {
        let resized;
        let image = if tile.image.dimensions() == (place.width, place.height) {
            tile.image
        } else {
            resized = imageops::resize(
                tile.image,
                place.width.max(1),
                place.height.max(1),
                imageops::FilterType::Triangle,
            );
            &resized
        };
        blit_rgba(&mut out, image, place.x, place.y);
    }
    Some(out)
}

/// The sidecar path for a capture: `<name>.png` gives `<name>.meta.json`.
pub fn meta_path(png: &Path) -> PathBuf {
    sidecar_path(png, META_SUFFIX)
}

/// The annotations sidecar: `<name>.png` gives `<name>.annotations.json`.
pub fn annotations_path(png: &Path) -> PathBuf {
    sidecar_path(png, ANNOTATIONS_SUFFIX)
}

/// The folder of images added in the editor: `<name>.png` gives
/// `<name>.assets/`. The sidecar names them, so it stays small and an image
/// outlives the file it came from.
pub fn assets_dir(png: &Path) -> PathBuf {
    sidecar_path(png, ASSETS_SUFFIX)
}

/// `<name>.<ext>` gives `<name><suffix>`.
pub(crate) fn sidecar_path(png: &Path, suffix: &str) -> PathBuf {
    let stem = png
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    png.with_file_name(format!("{stem}{suffix}"))
}

/// What is known about the capture, written beside it as `meta.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureMeta {
    pub version: u32,
    /// RFC 3339 local time.
    pub captured_at: String,
    pub mode: CaptureMode,
    /// The foreground application when the capture started.
    pub app: Option<String>,
    /// The foreground window's title when the capture started.
    pub window_title: Option<String>,
    pub width: u32,
    pub height: u32,
    /// Image pixels per point on the monitor the capture came from (2 on
    /// a Retina display). Absent in captures saved before it was recorded,
    /// and when the platform could not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_factor: Option<f64>,
    /// The mouse pointer as it was, kept apart from the pixels so the
    /// editor can show, move or hide it. Absent in captures saved before
    /// it was recorded, on Wayland, and when the pointer was outside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<CapturedPointer>,
}

/// A usable scale factor: finite and positive, else `None`.
pub fn valid_scale(scale: Option<f64>) -> Option<f64> {
    scale.filter(|scale| scale.is_finite() && *scale > 0.0)
}

/// Reads `<name>.meta.json`; `None` when it is missing or unreadable.
pub fn read_meta(png: &Path) -> Option<CaptureMeta> {
    let text = fs::read_to_string(meta_path(png)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The foreground application and window when a capture started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Foreground {
    pub app: Option<String>,
    pub window_title: Option<String>,
}

/// The files written for one capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedCapture {
    pub path: PathBuf,
    pub meta_path: PathBuf,
}

#[derive(Debug)]
pub enum SaveError {
    Io(io::Error),
    Image(image::ImageError),
    Json(serde_json::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "could not save the capture: {err}"),
            Self::Image(err) => write!(f, "could not encode the capture: {err}"),
            Self::Json(err) => write!(f, "could not write capture details: {err}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<image::ImageError> for SaveError {
    fn from(err: image::ImageError) -> Self {
        Self::Image(err)
    }
}

impl From<serde_json::Error> for SaveError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err)
    }
}

/// Saves `image` as a timestamped PNG under `originals/`, with its
/// `meta.json` sidecar beside it. `scale_factor` is the source
/// monitor's image pixels per point, when known.
pub fn save_capture(
    destination: &SaveDestination,
    image: &RgbaImage,
    mode: CaptureMode,
    foreground: &Foreground,
    scale_factor: Option<f64>,
    time: DateTime<Local>,
) -> Result<SavedCapture, SaveError> {
    save_capture_with_pointer(
        destination,
        image,
        mode,
        foreground,
        scale_factor,
        None,
        time,
    )
}

/// Encodes `image` as a PNG into memory so callers (disk save and macOS
/// clipboard) can reuse the bytes without encoding twice. Uses `PngEncoder`'s
/// default (`CompressionType::Fast` with `fdeflate` + `FilterType::Adaptive`),
/// which minimizes both encode time and output size on desktop screenshots.
pub(crate) fn encode_png_fast(image: &RgbaImage) -> Result<Vec<u8>, image::ImageError> {
    let mut bytes = Vec::with_capacity((image.as_raw().len() / 8).max(4096));
    PngEncoder::new(&mut bytes).write_image(
        image,
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(bytes)
}

/// [`save_capture`], keeping the mouse `pointer` in `meta.json`.
pub fn save_capture_with_pointer(
    destination: &SaveDestination,
    image: &RgbaImage,
    mode: CaptureMode,
    foreground: &Foreground,
    scale_factor: Option<f64>,
    pointer: Option<CapturedPointer>,
    time: DateTime<Local>,
) -> Result<SavedCapture, SaveError> {
    let (saved, _, _) = save_capture_encoded(
        destination,
        image,
        mode,
        foreground,
        scale_factor,
        pointer,
        time,
    )?;
    Ok(saved)
}

/// Saves `image` and its `meta.json`, also returning the metadata and encoded
/// PNG bytes so callers (the Library and clipboard) do not have to re-read
/// or re-encode the file.
pub(crate) fn save_capture_encoded(
    destination: &SaveDestination,
    image: &RgbaImage,
    mode: CaptureMode,
    foreground: &Foreground,
    scale_factor: Option<f64>,
    pointer: Option<CapturedPointer>,
    time: DateTime<Local>,
) -> Result<(SavedCapture, CaptureMeta, Vec<u8>), SaveError> {
    let meta = CaptureMeta {
        version: 1,
        captured_at: time.to_rfc3339(),
        mode,
        app: foreground.app.clone(),
        window_title: foreground.window_title.clone(),
        width: image.width(),
        height: image.height(),
        scale_factor: valid_scale(scale_factor),
        pointer,
    };
    let mut json = serde_json::to_string_pretty(&meta)?;
    json.push('\n');
    let png_bytes = encode_png_fast(image)?;
    let (path, mut file) =
        destination.reserve(ORIGINALS_DIR, &time, foreground.app.as_deref(), "png")?;
    let meta_path = meta_path(&path);
    let mut write = || -> Result<(), SaveError> {
        file.write_all(&png_bytes)?;
        file.flush()?;
        let mut sidecar = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&meta_path)?;
        if let Err(err) = sidecar.write_all(json.as_bytes()) {
            drop(sidecar);
            let _ = fs::remove_file(&meta_path);
            return Err(err.into());
        }
        Ok(())
    };
    if let Err(err) = write() {
        let _ = fs::remove_file(&path);
        return Err(err);
    }
    Ok((SavedCapture { path, meta_path }, meta, png_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use image::Rgba;
    use tempfile::TempDir;

    fn time() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 3, 7, 9, 5, 1).unwrap()
    }

    fn css(x: f64, y: f64, width: f64, height: f64) -> CssRect {
        CssRect {
            x,
            y,
            width,
            height,
        }
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn assets_dir_sits_beside_the_png() {
        assert_eq!(
            assets_dir(Path::new("/x/originals/Grab-it 2026-03-07 09-05-01.png")),
            PathBuf::from("/x/originals/Grab-it 2026-03-07 09-05-01.assets")
        );
    }

    #[test]
    fn meta_path_sits_beside_the_png() {
        assert_eq!(
            meta_path(Path::new("/x/originals/Grab-it 2026-03-07 09-05-01.png")),
            PathBuf::from("/x/originals/Grab-it 2026-03-07 09-05-01.meta.json")
        );
    }

    #[test]
    fn scale_one_keeps_css_pixels() {
        assert_eq!(
            css_to_image_rect(css(10.0, 20.0, 30.0, 40.0), 1.0, (100, 100)),
            Some(rect(10, 20, 30, 40))
        );
    }

    #[test]
    fn hidpi_scales_and_rounds_outwards() {
        assert_eq!(
            css_to_image_rect(css(10.0, 20.0, 30.0, 40.0), 2.0, (400, 400)),
            Some(rect(20, 40, 60, 80))
        );
        // 1.5x: 3.3 * 1.5 = 4.95 floors to 4; (3.3 + 10) * 1.5 = 19.95 ceils to 20.
        assert_eq!(
            css_to_image_rect(css(3.3, 0.0, 10.0, 10.0), 1.5, (400, 400)),
            Some(rect(4, 0, 16, 15))
        );
    }

    #[test]
    fn reversed_drags_are_normalised() {
        assert_eq!(
            css_to_image_rect(css(40.0, 60.0, -30.0, -40.0), 1.0, (100, 100)),
            Some(rect(10, 20, 30, 40))
        );
    }

    #[test]
    fn selections_are_clipped_to_the_image() {
        assert_eq!(
            css_to_image_rect(css(-5.0, 90.0, 20.0, 50.0), 1.0, (100, 100)),
            Some(rect(0, 90, 15, 10))
        );
        assert_eq!(
            css_to_image_rect(css(200.0, 0.0, 10.0, 10.0), 1.0, (100, 100)),
            None
        );
        assert_eq!(
            css_to_image_rect(css(5.0, 5.0, 0.0, 10.0), 1.0, (100, 100)),
            None
        );
        assert_eq!(
            css_to_image_rect(css(5.0, 5.0, 1.0, 1.0), 0.0, (100, 100)),
            None
        );
    }

    #[test]
    fn image_scale_follows_the_viewport_on_mixed_monitors() {
        // A 2x monitor: 2880 px shown in a 1440 CSS px wide overlay.
        assert_eq!(image_scale(2880, 1440.0, 1.0), 2.0);
        // A 1.25x monitor next to it.
        assert_eq!(image_scale(1920, 1536.0, 1.0), 1.25);
        assert_eq!(image_scale(1920, 0.0, 1.5), 1.5);
    }

    #[test]
    fn windows_screen_pixels_become_opaque_rgba() {
        let bgra = [10, 20, 30, 0, 40, 50, 60, 255];
        assert_eq!(bgra_to_rgba(&bgra), [30, 20, 10, 255, 60, 50, 40, 255]);
    }

    #[test]
    fn crop_copies_the_pixels_inside_the_rect() {
        let mut image = RgbaImage::new(4, 4);
        image.put_pixel(2, 1, Rgba([255, 0, 0, 255]));
        let cropped = crop(&image, rect(2, 1, 2, 2)).unwrap();
        assert_eq!(cropped.dimensions(), (2, 2));
        assert_eq!(cropped.get_pixel(0, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(crop(&image, rect(3, 3, 5, 5)).unwrap().dimensions(), (1, 1));
        assert!(crop(&image, rect(-5, 0, 5, 4)).is_none());
    }

    #[test]
    fn stitched_capture_scale_matches_the_monitor_layout() {
        assert_eq!(stitched_scale([].into_iter()), None);
        assert_eq!(stitched_scale([1.5, 1.5].into_iter()), Some(1.5));
        let mixed = Some(if cfg!(target_os = "macos") { 1.5 } else { 1.0 });
        assert_eq!(stitched_scale([1.5, 1.0].into_iter()), mixed);
        assert_eq!(stitched_scale([1.0, 1.5].into_iter()), mixed);
    }

    #[test]
    fn stitching_follows_the_desktop_layout() {
        let left = RgbaImage::from_pixel(2, 2, Rgba([1, 0, 0, 255]));
        let right = RgbaImage::from_pixel(3, 1, Rgba([2, 0, 0, 255]));
        let tiles = [
            Tile {
                x: -2,
                y: 0,
                width: 2,
                height: 2,
                image: &left,
            },
            Tile {
                x: 0,
                y: 1,
                width: 3,
                height: 1,
                image: &right,
            },
        ];
        let out = stitch(&tiles).unwrap();
        assert_eq!(out.dimensions(), (5, 2));
        assert_eq!(out.get_pixel(0, 0), &Rgba([1, 0, 0, 255]));
        assert_eq!(out.get_pixel(4, 1), &Rgba([2, 0, 0, 255]));
        // The gap above the right monitor stays transparent.
        assert_eq!(out.get_pixel(4, 0), &Rgba([0, 0, 0, 0]));
    }

    #[test]
    fn stitching_uses_the_densest_monitor() {
        // A Retina monitor (2 px per point) beside a 1x one.
        let retina = RgbaImage::new(4, 4);
        let plain = RgbaImage::new(2, 2);
        let tiles = [
            Tile {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
                image: &retina,
            },
            Tile {
                x: 2,
                y: 0,
                width: 2,
                height: 2,
                image: &plain,
            },
        ];
        let (size, places) = stitch_layout(&tiles).unwrap();
        assert_eq!(size, (8, 4));
        assert_eq!(places, vec![rect(0, 0, 4, 4), rect(4, 0, 4, 4)]);
        assert!(stitch_layout(&[]).is_none());
    }

    #[test]
    fn save_writes_the_png_and_its_sidecar() {
        let dir = TempDir::new().unwrap();
        let image = RgbaImage::from_pixel(3, 2, Rgba([9, 8, 7, 255]));
        let foreground = Foreground {
            app: Some("firefox".into()),
            window_title: Some("Docs".into()),
        };

        let saved = save_capture(
            &crate::media::SaveDestination::flat(dir.path()),
            &image,
            CaptureMode::Region,
            &foreground,
            Some(2.0),
            time(),
        )
        .unwrap();

        assert_eq!(saved.path.parent().unwrap(), dir.path().join(ORIGINALS_DIR));
        assert_eq!(image::open(&saved.path).unwrap().to_rgba8(), image);
        let meta: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&saved.meta_path).unwrap()).unwrap();
        assert_eq!(meta["version"], 1);
        assert_eq!(meta["mode"], "region");
        assert_eq!(meta["app"], "firefox");
        assert_eq!(meta["windowTitle"], "Docs");
        assert_eq!(meta["width"], 3);
        assert_eq!(meta["height"], 2);
        assert_eq!(meta["scaleFactor"], 2.0);
        assert_eq!(read_meta(&saved.path).unwrap().scale_factor, Some(2.0));
        assert!(
            meta["capturedAt"]
                .as_str()
                .unwrap()
                .starts_with("2026-03-07T09:05:01")
        );
    }

    #[test]
    fn an_unknown_scale_factor_is_left_out() {
        let dir = TempDir::new().unwrap();
        let image = RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 255]));
        for scale in [None, Some(0.0), Some(f64::NAN), Some(-1.0)] {
            let saved = save_capture(
                &crate::media::SaveDestination::flat(dir.path()),
                &image,
                CaptureMode::Screen,
                &Foreground::default(),
                scale,
                time(),
            )
            .unwrap();
            let text = fs::read_to_string(&saved.meta_path).unwrap();
            assert!(!text.contains("scaleFactor"), "{text}");
            assert_eq!(read_meta(&saved.path).unwrap().scale_factor, None);
        }
    }

    #[test]
    fn meta_written_before_the_scale_factor_still_reads() {
        let dir = TempDir::new().unwrap();
        let png = dir.path().join("shot.png");
        fs::write(
            meta_path(&png),
            r#"{"version":1,"capturedAt":"2026-03-07T09:05:01+00:00","mode":"region","app":null,"windowTitle":null,"width":3,"height":2}"#,
        )
        .unwrap();
        let meta = read_meta(&png).unwrap();
        assert_eq!(meta.width, 3);
        assert_eq!(meta.scale_factor, None);
        assert_eq!(meta.pointer, None);
        assert!(read_meta(&dir.path().join("missing.png")).is_none());
    }

    #[test]
    fn the_pointer_is_kept_in_meta_and_left_out_when_there_is_none() {
        let dir = TempDir::new().unwrap();
        let image = RgbaImage::from_pixel(3, 2, Rgba([0, 0, 0, 255]));
        let pointer = CapturedPointer {
            x: 2,
            y: 1,
            hot_x: 0,
            hot_y: 0,
            width: 12,
            height: 19,
            image: "iVBORw0KGgo=".into(),
        };
        let saved = save_capture_with_pointer(
            &crate::media::SaveDestination::flat(dir.path()),
            &image,
            CaptureMode::Region,
            &Foreground::default(),
            None,
            Some(pointer.clone()),
            time(),
        )
        .unwrap();
        let meta: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&saved.meta_path).unwrap()).unwrap();
        assert_eq!(meta["pointer"]["x"], 2);
        assert_eq!(meta["pointer"]["hotX"], 0);
        assert_eq!(meta["pointer"]["width"], 12);
        assert_eq!(read_meta(&saved.path).unwrap().pointer, Some(pointer));

        let saved = save_capture(
            &crate::media::SaveDestination::flat(dir.path()),
            &image,
            CaptureMode::Region,
            &Foreground::default(),
            None,
            time(),
        )
        .unwrap();
        let text = fs::read_to_string(&saved.meta_path).unwrap();
        assert!(!text.contains("pointer"), "{text}");
    }

    #[test]
    fn crop_matches_imageops_crop_imm() {
        let image = RgbaImage::from_fn(20, 15, |x, y| {
            Rgba([(x * 11) as u8, (y * 13) as u8, (x + y) as u8, 255])
        });
        let r = rect(3, 4, 10, 7);
        let fast = crop(&image, r).unwrap();
        let reference = imageops::crop_imm(&image, 3, 4, 10, 7).to_image();
        assert_eq!(fast, reference);
    }

    #[test]
    fn stitch_fast_paths_and_gap_fallback_preserve_pixels() {
        let left = RgbaImage::from_fn(4, 3, |x, y| Rgba([10 + x as u8, y as u8, 1, 255]));
        let right = RgbaImage::from_fn(4, 3, |x, y| Rgba([50 + x as u8, y as u8, 2, 255]));

        // Single unscaled tile fast path.
        let single = stitch(&[Tile {
            x: 0,
            y: 0,
            width: 4,
            height: 3,
            image: &left,
        }])
        .unwrap();
        assert_eq!(single, left);

        // Contiguous side-by-side monitors (passed out of order).
        let dual = stitch(&[
            Tile {
                x: 4,
                y: 0,
                width: 4,
                height: 3,
                image: &right,
            },
            Tile {
                x: 0,
                y: 0,
                width: 4,
                height: 3,
                image: &left,
            },
        ])
        .unwrap();
        assert_eq!(dual.dimensions(), (8, 3));
        assert_eq!(dual.get_pixel(1, 2), left.get_pixel(1, 2));
        assert_eq!(dual.get_pixel(5, 2), right.get_pixel(1, 2));

        // Non-contiguous monitors with a gap fall back to transparent canvas.
        let gapped = stitch(&[
            Tile {
                x: 0,
                y: 0,
                width: 4,
                height: 3,
                image: &left,
            },
            Tile {
                x: 6,
                y: 0,
                width: 4,
                height: 3,
                image: &right,
            },
        ])
        .unwrap();
        assert_eq!(gapped.dimensions(), (10, 3));
        assert_eq!(gapped.get_pixel(4, 0), &Rgba([0, 0, 0, 0]));
        assert_eq!(gapped.get_pixel(7, 1), right.get_pixel(1, 1));
    }

    #[test]
    fn blit_rgba_clips_negative_and_overflowing_offsets() {
        let mut dst = RgbaImage::from_pixel(4, 4, Rgba([0, 0, 0, 255]));
        let src = RgbaImage::from_fn(3, 3, |x, y| Rgba([x as u8 + 1, y as u8 + 1, 9, 255]));
        blit_rgba(&mut dst, &src, -1, -1);
        assert_eq!(dst.get_pixel(0, 0), &Rgba([2, 2, 9, 255]));
        assert_eq!(dst.get_pixel(1, 1), &Rgba([3, 3, 9, 255]));
        assert_eq!(dst.get_pixel(2, 2), &Rgba([0, 0, 0, 255]));
        // Completely off-canvas does nothing.
        let before = dst.clone();
        blit_rgba(&mut dst, &src, 10, 10);
        blit_rgba(&mut dst, &src, -10, -10);
        assert_eq!(dst, before);
    }
}
