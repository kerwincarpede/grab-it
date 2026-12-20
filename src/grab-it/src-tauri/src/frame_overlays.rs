//! Click rings and the keystroke label, drawn into a recording's frames
//! after the pointer and before encoding, so they need no window of their
//! own on screen.
//!
//! A ring is drawn where the pointer was in the first frame grabbed after
//! the click, which keeps it in the frame's own pixels on every platform,
//! and grows and fades out over [`RING_FADE`]. The label of the last keys
//! pressed (see input.rs) sits at the bottom centre, stays for
//! [`LABEL_HOLD`] after the last key and then fades over [`LABEL_FADE`].
//! Its text is drawn in the cut-down DejaVu Sans Bold in fonts/, which has
//! the macOS key symbols.
//!
//! Sizes are in points, times the monitor's scale factor in pixels.

use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::RgbaImage;

use crate::{
    input::{self, InputEvent, InputKind},
    pixel_format::{ColorOrder, NativeFrame},
    pointer::div255,
};

/// How long a click ring takes to fade out.
pub const RING_FADE: Duration = Duration::from_millis(500);
/// How long the keystroke label stays after the last key.
pub const LABEL_HOLD: Duration = Duration::from_millis(1500);
/// How long it then takes to fade out.
pub const LABEL_FADE: Duration = Duration::from_millis(250);

/// The ring's radius, in points, as it appears and once it has faded.
const RING_START: f32 = 14.0;
const RING_END: f32 = 26.0;
/// The ring's line width, in points.
const RING_WIDTH: f32 = 3.0;
const RING_COLOUR: [u8; 3] = [255, 184, 0];
/// How opaque the ring's line and the disc inside it start out.
const RING_OPACITY: f32 = 0.9;
const DISC_OPACITY: f32 = 0.25;

/// The label's text size, padding, corner radius and distance from the
/// frame's bottom edge, in points.
const LABEL_TEXT: f32 = 26.0;
const LABEL_PADDING: (f32, f32) = (16.0, 9.0);
const LABEL_RADIUS: f32 = 10.0;
const LABEL_MARGIN: f32 = 32.0;
const LABEL_BACKGROUND: [u8; 3] = [24, 24, 27];
const LABEL_OPACITY: f32 = 0.8;
const LABEL_TEXT_COLOUR: [u8; 3] = [255, 255, 255];

static FONT: &[u8] = include_bytes!("../fonts/DejaVuSans-Bold-keys.ttf");

/// Parsed keystroke font, cached for the life of the process.
fn cached_font() -> Option<&'static FontRef<'static>> {
    static PARSED: OnceLock<Option<FontRef<'static>>> = OnceLock::new();
    PARSED
        .get_or_init(|| FontRef::try_from_slice(FONT).ok())
        .as_ref()
}

/// How opaque a ring is `age` after its click: from 1 down to 0 over
/// [`RING_FADE`], then None, when it is gone.
pub fn ring_alpha(age: Duration) -> Option<f32> {
    (age < RING_FADE).then(|| 1.0 - age.as_secs_f32() / RING_FADE.as_secs_f32())
}

/// A ring's radius `age` after its click, in points: it grows as it fades.
fn ring_radius(age: Duration) -> f32 {
    let progress = (age.as_secs_f32() / RING_FADE.as_secs_f32()).min(1.0);
    RING_START + (RING_END - RING_START) * progress
}

/// How opaque the label is `since` the last key: fully until
/// [`LABEL_HOLD`], then down to 0 over [`LABEL_FADE`], then None.
pub fn label_alpha(since: Duration) -> Option<f32> {
    if since < LABEL_HOLD {
        return Some(1.0);
    }
    let fading = since - LABEL_HOLD;
    (fading < LABEL_FADE).then(|| 1.0 - fading.as_secs_f32() / LABEL_FADE.as_secs_f32())
}

#[derive(Debug, Clone, PartialEq)]
struct Ring {
    at: Instant,
    centre: (i32, i32),
}

#[derive(Debug, Clone, PartialEq)]
struct Label {
    text: String,
    at: Instant,
}

/// Pre-rasterized keystroke label bitmap (premultiplied RGBA) cached across
/// consecutive frames so text shaping, rounded-rect SDF and glyph outlining
/// run once per keystroke change instead of 60 times a second.
struct CachedLabel {
    text: String,
    frame_size: (u32, u32),
    scale_bits: u32,
    left: i64,
    top: i64,
    width: u32,
    height: u32,
    /// Premultiplied `[r, g, b, a]` per pixel, row-major.
    pixels: Vec<[u8; 4]>,
}

/// What is drawn over the frames of one recording.
pub struct Overlays {
    input: Option<input::Capture>,
    /// Frame pixels per point.
    scale: f32,
    rings: Vec<Ring>,
    label: Option<Label>,
    cached_label: Option<CachedLabel>,
}

impl Overlays {
    /// Draws nothing.
    pub fn none() -> Self {
        Self {
            input: None,
            scale: 1.0,
            rings: Vec::new(),
            label: None,
            cached_label: None,
        }
    }

    /// Watches the mouse for `clicks` and the keyboard for `keys`, for a
    /// monitor of `scale_factor`. Draws nothing if neither is asked for, or
    /// if input cannot be watched; the recording goes ahead either way.
    pub fn start(clicks: bool, keys: bool, scale_factor: f64) -> Self {
        let mut overlays = Self::none();
        overlays.scale = frame_scale(scale_factor);
        if clicks || keys {
            match input::Capture::start(clicks, keys) {
                Ok(capture) => overlays.input = Some(capture),
                Err(err) => eprintln!("Grab-it: recording without clicks or keystrokes: {err}"),
            }
        }
        overlays
    }

    /// Draws the rings and label into `frame`, grabbed at `now` with the
    /// pointer at `pointer` in its pixels.
    pub fn apply(&mut self, frame: &mut RgbaImage, pointer: Option<(i32, i32)>, now: Instant) {
        if let Some(input) = &self.input {
            let events = input.take();
            self.add(events, pointer);
        }
        self.draw(frame, now);
    }

    /// Draws the rings and label into a frame in its native pixel order
    /// (`RGBA` or `BGRA`), as [`Self::apply`] does. Says whether anything was
    /// drawn.
    pub fn apply_native(
        &mut self,
        frame: &mut NativeFrame,
        pointer: Option<(i32, i32)>,
        now: Instant,
    ) -> bool {
        if let Some(input) = &self.input {
            let events = input.take();
            self.add(events, pointer);
        }
        self.draw_canvas(
            &mut Canvas {
                pixels: &mut frame.data,
                width: frame.width,
                height: frame.height,
                order: frame.order,
            },
            now,
        )
    }

    /// Whether a ring or the label is showing, or clicks or keys are waiting
    /// to be taken. While it is false, an unchanged frame can be written
    /// again as it was.
    pub fn may_draw(&self) -> bool {
        !self.rings.is_empty()
            || self.label.is_some()
            || self.input.as_ref().is_some_and(input::Capture::has_events)
    }

    /// Takes in the clicks and keys since the last frame. A click is placed
    /// where the pointer is in this frame, and left out when that is not
    /// known.
    pub fn add(&mut self, events: Vec<InputEvent>, pointer: Option<(i32, i32)>) {
        for event in events {
            match event.kind {
                InputKind::Click => {
                    if let Some(centre) = pointer {
                        self.rings.push(Ring {
                            at: event.at,
                            centre,
                        });
                    }
                }
                InputKind::Keys(text) => {
                    self.label = Some(Label { text, at: event.at });
                }
            }
        }
    }

    /// Draws what is still showing at `now` and forgets what has faded.
    pub fn draw(&mut self, frame: &mut RgbaImage, now: Instant) {
        let (width, height) = frame.dimensions();
        self.draw_canvas(
            &mut Canvas {
                pixels: frame.as_mut(),
                width,
                height,
                order: ColorOrder::Rgba,
            },
            now,
        );
    }

    /// Draws what is still showing at `now` and forgets what has faded. Says
    /// whether anything was drawn.
    fn draw_canvas(&mut self, frame: &mut Canvas<'_>, now: Instant) -> bool {
        let scale = self.scale;
        let mut drew = false;
        self.rings.retain(|ring| {
            let age = now.saturating_duration_since(ring.at);
            let Some(alpha) = ring_alpha(age) else {
                return false;
            };
            draw_ring(frame, ring.centre, ring_radius(age) * scale, scale, alpha);
            drew = true;
            true
        });
        if let Some(label) = &self.label {
            match label_alpha(now.saturating_duration_since(label.at)) {
                Some(alpha) => {
                    drew = true;
                    let frame_size = (frame.width, frame.height);
                    let scale_bits = scale.to_bits();
                    let matches = self.cached_label.as_ref().is_some_and(|cached| {
                        cached.text == label.text
                            && cached.frame_size == frame_size
                            && cached.scale_bits == scale_bits
                    });
                    if !matches {
                        self.cached_label = rasterize_label(&label.text, frame_size, scale);
                    }
                    if let Some(cached) = &self.cached_label {
                        blit_cached_label(frame, cached, alpha);
                    }
                }
                None => {
                    self.label = None;
                    self.cached_label = None;
                }
            }
        }
        drew
    }
}

/// A frame's packed 32-bit pixels, in either channel order.
struct Canvas<'a> {
    pixels: &'a mut [u8],
    width: u32,
    height: u32,
    order: ColorOrder,
}

/// Frame pixels per point for a monitor of `scale_factor`.
fn frame_scale(scale_factor: f64) -> f32 {
    if scale_factor.is_finite() {
        scale_factor.clamp(1.0, 4.0) as f32
    } else {
        1.0
    }
}

/// Blends straight `colour` over one RGBA pixel at integer `alpha` (0..=255).
#[inline]
fn blend_pixel(dst: &mut [u8; 4], colour: [u8; 3], alpha: u32) {
    let inv = 255 - alpha;
    *dst = [
        div255(u32::from(dst[0]) * inv + u32::from(colour[0]) * alpha) as u8,
        div255(u32::from(dst[1]) * inv + u32::from(colour[1]) * alpha) as u8,
        div255(u32::from(dst[2]) * inv + u32::from(colour[2]) * alpha) as u8,
        255,
    ];
}

/// A ring of `radius` pixels around `centre`, with a faint disc inside.
/// Exploits 4-way quadrant symmetry so `sqrt` runs at most once for up to
/// four symmetric pixels, and skips `sqrt` completely inside the inner disc.
fn draw_ring(frame: &mut Canvas<'_>, centre: (i32, i32), radius: f32, scale: f32, alpha: f32) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    let half_width = RING_WIDTH * scale / 2.0;
    let reach = (radius + half_width + 1.0).ceil() as i64;
    let (cx, cy) = (i64::from(centre.0), i64::from(centre.1));
    let (frame_w, frame_h) = (i64::from(frame.width), i64::from(frame.height));
    if cx + reach < 0 || cx - reach >= frame_w || cy + reach < 0 || cy - reach >= frame_h {
        return;
    }

    let outer = radius + half_width + 0.5;
    let outer_sq = outer * outer;
    let inner = (radius - half_width - 0.5).max(0.0);
    let inner_sq = inner * inner;
    let disc_alpha = (DISC_OPACITY * alpha * 255.0).round() as u32;
    let stride = frame.width as usize * 4;
    let colour = frame.order.arrange(RING_COLOUR);
    let raw = &mut *frame.pixels;

    let mut plot = |x: i64, y: i64, a_u32: u32| {
        if x >= 0 && x < frame_w && y >= 0 && y < frame_h {
            let off = y as usize * stride + x as usize * 4;
            let dst: &mut [u8; 4] = (&mut raw[off..off + 4]).try_into().unwrap();
            blend_pixel(dst, colour, a_u32);
        }
    };

    for dy in 0..=reach {
        let dy_f = dy as f32;
        let dy_sq = dy_f * dy_f;
        if dy_sq >= outer_sq {
            break;
        }
        let y_pos = cy + dy;
        let y_neg = cy - dy;
        let has_y_pos = y_pos >= 0 && y_pos < frame_h;
        let has_y_neg = dy != 0 && y_neg >= 0 && y_neg < frame_h;
        if !has_y_pos && !has_y_neg {
            continue;
        }
        let max_dx = (outer_sq - dy_sq).sqrt().floor() as i64;
        for dx in 0..=max_dx {
            let dx_f = dx as f32;
            let dist_sq = dx_f * dx_f + dy_sq;
            let a_u32 = if dist_sq <= inner_sq {
                disc_alpha
            } else {
                let distance = dist_sq.sqrt();
                let line = (half_width + 0.5 - (distance - radius).abs()).clamp(0.0, 1.0);
                let inside = (radius - distance + 0.5).clamp(0.0, 1.0);
                let coverage = line * RING_OPACITY + (1.0 - line) * inside * DISC_OPACITY;
                ((coverage * alpha * 255.0).round() as u32).min(255)
            };
            if a_u32 == 0 {
                continue;
            }
            if has_y_pos {
                plot(cx + dx, y_pos, a_u32);
                if dx != 0 {
                    plot(cx - dx, y_pos, a_u32);
                }
            }
            if has_y_neg {
                plot(cx + dx, y_neg, a_u32);
                if dx != 0 {
                    plot(cx - dx, y_neg, a_u32);
                }
            }
        }
    }
}

/// How far a pixel centre is outside a rounded rectangle: negative inside.
fn rounded_rect_distance(
    point: (f32, f32),
    centre: (f32, f32),
    half: (f32, f32),
    radius: f32,
) -> f32 {
    let qx = (point.0 - centre.0).abs() - (half.0 - radius);
    let qy = (point.1 - centre.1).abs() - (half.1 - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

/// `text`'s width at `size` pixels, and its ascent and descent.
fn measure(font: &FontRef<'_>, text: &str, size: f32) -> (f32, f32, f32) {
    let scaled = font.as_scaled(PxScale::from(size));
    let width: f32 = text
        .chars()
        .map(|c| scaled.h_advance(scaled.glyph_id(c)))
        .sum();
    (width, scaled.ascent(), scaled.descent())
}

/// Where the label goes in a frame of `frame` pixels: its box's top-left
/// corner and size, and its text size, all in pixels. The text shrinks to
/// fit a narrow frame, and the box keeps clear of the bottom edge.
fn label_layout(
    frame: (u32, u32),
    text_width_at: impl Fn(f32) -> f32,
    line_height_at: impl Fn(f32) -> f32,
    scale: f32,
) -> ((f32, f32), (f32, f32), f32) {
    let (frame_width, frame_height) = (frame.0 as f32, frame.1 as f32);
    let padding = (LABEL_PADDING.0 * scale, LABEL_PADDING.1 * scale);
    let mut size = LABEL_TEXT * scale;
    let room = (frame_width - 2.0 * padding.0 - 2.0 * scale * 8.0).max(1.0);
    let natural = text_width_at(size);
    if natural > room {
        size *= room / natural;
    }
    let width = text_width_at(size) + 2.0 * padding.0;
    let height = line_height_at(size) + 2.0 * padding.1;
    let left = (frame_width - width) / 2.0;
    let top = (frame_height - LABEL_MARGIN * scale - height).max(0.0);
    ((left, top), (width, height), size)
}

/// Rasterizes the keystroke label pill and its glyphs once into a premultiplied
/// RGBA sprite so subsequent frames only need a fast integer blit.
fn rasterize_label(text: &str, frame_size: (u32, u32), scale: f32) -> Option<CachedLabel> {
    let font = cached_font()?;
    let ((left, top), (width, height), size) = label_layout(
        frame_size,
        |size| measure(font, text, size).0,
        |size| {
            let (_, ascent, descent) = measure(font, text, size);
            ascent - descent
        },
        scale,
    );
    let bg_x0 = left.floor() as i64;
    let bg_x1 = (left + width).ceil() as i64;
    let bg_y0 = top.floor() as i64;
    let bg_y1 = (top + height).ceil() as i64;

    let scaled = font.as_scaled(PxScale::from(size));
    let baseline = top + LABEL_PADDING.1 * scale + scaled.ascent();
    let mut cursor_x = left + LABEL_PADDING.0 * scale;
    let mut glyphs = Vec::with_capacity(text.len());
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (bg_x0, bg_y0, bg_x1, bg_y1);
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        let glyph = id.with_scale_and_position(size, point(cursor_x, baseline));
        cursor_x += scaled.h_advance(id);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            min_x = min_x.min(bounds.min.x as i64);
            min_y = min_y.min(bounds.min.y as i64);
            max_x = max_x.max(bounds.max.x.ceil() as i64);
            max_y = max_y.max(bounds.max.y.ceil() as i64);
            glyphs.push(outlined);
        }
    }
    let sprite_w = (max_x - min_x).max(0) as usize;
    let sprite_h = (max_y - min_y).max(0) as usize;
    if sprite_w == 0 || sprite_h == 0 {
        return None;
    }

    let mut buf = vec![[0.0f32; 4]; sprite_w * sprite_h];
    let radius = (LABEL_RADIUS * scale).min(height / 2.0);
    let half = (width / 2.0, height / 2.0);
    let centre = (left + half.0, top + half.1);
    let bg_r = f32::from(LABEL_BACKGROUND[0]);
    let bg_g = f32::from(LABEL_BACKGROUND[1]);
    let bg_b = f32::from(LABEL_BACKGROUND[2]);
    for y in bg_y0..bg_y1 {
        let sy = (y - min_y) as usize;
        for x in bg_x0..bg_x1 {
            let pixel = (x as f32 + 0.5, y as f32 + 0.5);
            let cov = (0.5 - rounded_rect_distance(pixel, centre, half, radius)).clamp(0.0, 1.0);
            let a = cov * LABEL_OPACITY;
            if a > 0.0 {
                let idx = sy * sprite_w + (x - min_x) as usize;
                buf[idx] = [bg_r * a, bg_g * a, bg_b * a, a];
            }
        }
    }

    let tx_r = f32::from(LABEL_TEXT_COLOUR[0]);
    let tx_g = f32::from(LABEL_TEXT_COLOUR[1]);
    let tx_b = f32::from(LABEL_TEXT_COLOUR[2]);
    for outlined in glyphs {
        let bounds = outlined.px_bounds();
        let gx0 = bounds.min.x as i64 - min_x;
        let gy0 = bounds.min.y as i64 - min_y;
        outlined.draw(|gx, gy, coverage| {
            let a = coverage.clamp(0.0, 1.0);
            if a <= 0.0 {
                return;
            }
            let sx = gx0 + i64::from(gx);
            let sy = gy0 + i64::from(gy);
            if sx < 0 || sy < 0 || sx >= sprite_w as i64 || sy >= sprite_h as i64 {
                return;
            }
            let idx = sy as usize * sprite_w + sx as usize;
            let inv = 1.0 - a;
            let dst = &mut buf[idx];
            dst[0] = dst[0] * inv + tx_r * a;
            dst[1] = dst[1] * inv + tx_g * a;
            dst[2] = dst[2] * inv + tx_b * a;
            dst[3] = dst[3] * inv + a;
        });
    }

    let pixels = buf
        .into_iter()
        .map(|[r, g, b, a]| {
            [
                r.clamp(0.0, 255.0).round() as u8,
                g.clamp(0.0, 255.0).round() as u8,
                b.clamp(0.0, 255.0).round() as u8,
                (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ]
        })
        .collect();

    Some(CachedLabel {
        text: text.to_owned(),
        frame_size,
        scale_bits: scale.to_bits(),
        left: min_x,
        top: min_y,
        width: sprite_w as u32,
        height: sprite_h as u32,
        pixels,
    })
}

/// Composites a cached premultiplied RGBA keystroke label onto `frame` at `alpha`.
fn blit_cached_label(frame: &mut Canvas<'_>, label: &CachedLabel, alpha: f32) {
    let alpha_u32 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if alpha_u32 == 0 {
        return;
    }
    let (frame_w, frame_h) = (i64::from(frame.width), i64::from(frame.height));
    let x_start = label.left.max(0);
    let y_start = label.top.max(0);
    let x_end = (label.left + i64::from(label.width)).min(frame_w);
    let y_end = (label.top + i64::from(label.height)).min(frame_h);
    if x_start >= x_end || y_start >= y_end {
        return;
    }
    let src_stride = label.width as usize;
    let dst_stride = frame.width as usize * 4;
    let bgra = frame.order == ColorOrder::Bgra;
    let raw = &mut *frame.pixels;
    let src_x0 = (x_start - label.left) as usize;
    let dst_x0 = x_start as usize;
    let count = (x_end - x_start) as usize;

    if alpha_u32 == 255 {
        for y in y_start..y_end {
            let src_start = (y - label.top) as usize * src_stride + src_x0;
            let src_row = &label.pixels[src_start..src_start + count];
            let dst_start = y as usize * dst_stride + dst_x0 * 4;
            let dst_row = &mut raw[dst_start..dst_start + count * 4];
            for (dst, &[sr, sg, sb, sa]) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row) {
                if sa == 0 {
                    continue;
                }
                let (sr, sb) = if bgra { (sb, sr) } else { (sr, sb) };
                let inv = 255 - u32::from(sa);
                *dst = [
                    (u32::from(sr) + div255(u32::from(dst[0]) * inv)).min(255) as u8,
                    (u32::from(sg) + div255(u32::from(dst[1]) * inv)).min(255) as u8,
                    (u32::from(sb) + div255(u32::from(dst[2]) * inv)).min(255) as u8,
                    255,
                ];
            }
        }
    } else {
        for y in y_start..y_end {
            let src_start = (y - label.top) as usize * src_stride + src_x0;
            let src_row = &label.pixels[src_start..src_start + count];
            let dst_start = y as usize * dst_stride + dst_x0 * 4;
            let dst_row = &mut raw[dst_start..dst_start + count * 4];
            for (dst, &[sr, sg, sb, sa]) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row) {
                if sa == 0 {
                    continue;
                }
                let (sr, sb) = if bgra { (sb, sr) } else { (sr, sb) };
                let ea = div255(u32::from(sa) * alpha_u32);
                if ea == 0 {
                    continue;
                }
                let inv = 255 - ea;
                let pr = div255(u32::from(sr) * alpha_u32);
                let pg = div255(u32::from(sg) * alpha_u32);
                let pb = div255(u32::from(sb) * alpha_u32);
                *dst = [
                    (pr + div255(u32::from(dst[0]) * inv)).min(255) as u8,
                    (pg + div255(u32::from(dst[1]) * inv)).min(255) as u8,
                    (pb + div255(u32::from(dst[2]) * inv)).min(255) as u8,
                    255,
                ];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn black(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_pixel(width, height, BLACK)
    }

    fn changed(frame: &RgbaImage) -> usize {
        frame.pixels().filter(|pixel| **pixel != BLACK).count()
    }

    #[test]
    fn a_click_ring_fades_over_half_a_second() {
        assert_eq!(ring_alpha(Duration::ZERO), Some(1.0));
        assert_eq!(ring_alpha(ms(250)), Some(0.5));
        assert!(ring_alpha(ms(499)).unwrap() > 0.0);
        assert_eq!(ring_alpha(ms(500)), None);
        assert_eq!(ring_alpha(Duration::from_secs(9)), None);
        // It grows as it fades.
        assert_eq!(ring_radius(Duration::ZERO), RING_START);
        assert_eq!(ring_radius(ms(500)), RING_END);
        assert!(ring_radius(ms(250)) > RING_START);
    }

    #[test]
    fn the_label_holds_for_a_second_and_a_half_then_fades() {
        assert_eq!(label_alpha(Duration::ZERO), Some(1.0));
        assert_eq!(label_alpha(ms(1499)), Some(1.0));
        let fading = label_alpha(LABEL_HOLD + LABEL_FADE / 2).unwrap();
        assert!((fading - 0.5).abs() < 1e-3, "{fading}");
        assert_eq!(label_alpha(LABEL_HOLD + LABEL_FADE), None);
    }

    #[test]
    fn a_ring_is_drawn_where_the_pointer_was_and_then_forgotten() {
        let start = Instant::now();
        let mut overlays = Overlays::none();
        overlays.add(
            vec![InputEvent {
                at: start,
                kind: InputKind::Click,
                position: None,
            }],
            Some((40, 40)),
        );
        let mut frame = black(80, 80);
        overlays.draw(&mut frame, start);
        // On the ring, the line is drawn; the click itself gets the disc;
        // well outside, nothing.
        let on_line = frame.get_pixel(40 + RING_START as u32, 40);
        assert!(on_line.0[0] > 200 && on_line.0[2] < 50, "{on_line:?}");
        let centre = frame.get_pixel(40, 40);
        assert!(centre.0[0] > 0 && centre.0[0] < on_line.0[0], "{centre:?}");
        assert_eq!(frame.get_pixel(2, 2), &BLACK);

        // Halfway through, fainter and bigger.
        let mut half = black(80, 80);
        overlays.draw(&mut half, start + ms(250));
        let radius = ring_radius(ms(250)).round() as u32;
        let faded = half.get_pixel(40 + radius, 40);
        assert!(faded.0[0] < on_line.0[0] && faded.0[0] > 50, "{faded:?}");

        // Gone after half a second, and not kept.
        let mut later = black(80, 80);
        overlays.draw(&mut later, start + ms(500));
        assert_eq!(changed(&later), 0);
        assert!(overlays.rings.is_empty());
    }

    #[test]
    fn a_click_with_no_pointer_is_left_out() {
        let mut overlays = Overlays::none();
        overlays.add(
            vec![InputEvent {
                at: Instant::now(),
                kind: InputKind::Click,
                position: None,
            }],
            None,
        );
        assert!(overlays.rings.is_empty());
    }

    #[test]
    fn rings_near_the_edge_are_clipped() {
        let start = Instant::now();
        let mut overlays = Overlays::none();
        overlays.add(
            vec![InputEvent {
                at: start,
                kind: InputKind::Click,
                position: None,
            }],
            Some((-5, 3)),
        );
        let mut frame = black(20, 20);
        overlays.draw(&mut frame, start);
        assert!(changed(&frame) > 0);
    }

    #[test]
    fn the_label_sits_at_the_bottom_centre_and_shows_the_last_keys() {
        let start = Instant::now();
        let mut overlays = Overlays::none();
        overlays.add(
            vec![
                InputEvent {
                    at: start,
                    kind: InputKind::Keys("A".into()),
                    position: None,
                },
                InputEvent {
                    at: start + ms(100),
                    kind: InputKind::Keys("Ctrl Shift 4".into()),
                    position: None,
                },
            ],
            None,
        );
        assert_eq!(overlays.label.as_ref().unwrap().text, "Ctrl Shift 4");
        let mut frame = black(400, 200);
        overlays.draw(&mut frame, start + ms(100));
        // Drawn only in the bottom half, around the centre.
        let mut drawn = (u32::MAX, 0, u32::MAX, 0);
        for (x, y, pixel) in frame.enumerate_pixels() {
            if *pixel != BLACK {
                drawn = (
                    drawn.0.min(x),
                    drawn.1.max(x),
                    drawn.2.min(y),
                    drawn.3.max(y),
                );
            }
        }
        let (left, right, top, bottom) = drawn;
        assert!(top > 100, "top {top}");
        assert!(bottom < 200 - LABEL_MARGIN as u32 + 1, "bottom {bottom}");
        let middle = (left + right) / 2;
        assert!(middle.abs_diff(200) <= 2, "{left}..{right}");
        // The text is white on the dark box.
        assert!(
            frame
                .pixels()
                .any(|pixel| pixel.0[0] > 240 && pixel.0[1] > 240 && pixel.0[2] > 240)
        );

        // Still there 1.5 s after the last key; gone once faded.
        let mut held = black(400, 200);
        overlays.draw(&mut held, start + ms(100) + ms(1499));
        assert_eq!(changed(&held), changed(&frame));
        let mut gone = black(400, 200);
        overlays.draw(&mut gone, start + ms(100) + LABEL_HOLD + LABEL_FADE);
        assert_eq!(changed(&gone), 0);
        assert!(overlays.label.is_none());
    }

    #[test]
    fn the_font_has_every_key_symbol() {
        let font = FontRef::try_from_slice(FONT).unwrap();
        for c in "⌘⌃⌥⇧↩⌫⌦⇥⇪←→↑↓↖↘⇞⇟ AZ09`-=[];'\\,./+*".chars() {
            assert_ne!(font.glyph_id(c).0, 0, "no glyph for {c:?}");
        }
    }

    #[test]
    fn a_long_label_shrinks_to_fit_a_narrow_frame() {
        // Text 10 px wide per pixel of size: 260 px at 26 px.
        let width_at = |size: f32| size * 10.0;
        let height_at = |size: f32| size * 1.2;
        let ((left, top), (width, height), size) =
            label_layout((1000, 600), width_at, height_at, 1.0);
        assert_eq!(size, LABEL_TEXT);
        assert_eq!(width, 260.0 + 2.0 * LABEL_PADDING.0);
        assert_eq!(left, (1000.0 - width) / 2.0);
        assert_eq!(top, 600.0 - LABEL_MARGIN - height);

        let ((left, _), (width, _), size) = label_layout((200, 600), width_at, height_at, 1.0);
        assert!(size < LABEL_TEXT);
        assert!(left >= 0.0 && left + width <= 200.0, "{left} + {width}");

        // A frame too short for the margin keeps the label inside it.
        let ((_, top), _, _) = label_layout((1000, 40), width_at, height_at, 1.0);
        assert_eq!(top, 0.0);
        // HiDPI: twice the pixels.
        let (_, _, size) = label_layout((4000, 2000), width_at, height_at, 2.0);
        assert_eq!(size, LABEL_TEXT * 2.0);
    }

    #[test]
    fn scale_factors_are_kept_sensible() {
        assert_eq!(frame_scale(2.0), 2.0);
        assert_eq!(frame_scale(0.5), 1.0);
        assert_eq!(frame_scale(f64::NAN), 1.0);
        assert_eq!(frame_scale(9.0), 4.0);
    }

    #[test]
    fn draw_ring_matches_brute_force_reference() {
        let mut fast = RgbaImage::from_pixel(120, 120, Rgba([40, 80, 120, 255]));
        let mut reference = fast.clone();
        let centre = (58, 61);
        let scale = 2.0;
        let radius = 34.0;
        let alpha = 0.72;
        let (width, height) = fast.dimensions();
        draw_ring(
            &mut Canvas {
                pixels: fast.as_mut(),
                width,
                height,
                order: ColorOrder::Rgba,
            },
            centre,
            radius,
            scale,
            alpha,
        );

        let half_width = RING_WIDTH * scale / 2.0;
        let reach = (radius + half_width + 1.0).ceil() as i64;
        for y in i64::from(centre.1) - reach..=i64::from(centre.1) + reach {
            for x in i64::from(centre.0) - reach..=i64::from(centre.0) + reach {
                if x < 0 || y < 0 || x >= 120 || y >= 120 {
                    continue;
                }
                let dx = (x - i64::from(centre.0)) as f32;
                let dy = (y - i64::from(centre.1)) as f32;
                let distance = (dx * dx + dy * dy).sqrt();
                let line = (half_width + 0.5 - (distance - radius).abs()).clamp(0.0, 1.0);
                let inside = (radius - distance + 0.5).clamp(0.0, 1.0);
                let coverage = line * RING_OPACITY + (1.0 - line) * inside * DISC_OPACITY;
                let a = (coverage * alpha).clamp(0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let pixel = reference.get_pixel_mut(x as u32, y as u32);
                for (c, &v) in RING_COLOUR.iter().enumerate() {
                    let under = f32::from(pixel.0[c]);
                    pixel.0[c] = (under + (f32::from(v) - under) * a).round() as u8;
                }
                pixel.0[3] = 255;
            }
        }
        // Integer quantization of alpha introduces at most ±1 LSB difference.
        for (a, b) in fast.as_raw().iter().zip(reference.as_raw()) {
            assert!(a.abs_diff(*b) <= 1, "fast={a} ref={b}");
        }
    }

    #[test]
    fn label_cache_invalidates_on_text_change_and_blits_while_fading() {
        let start = Instant::now();
        let mut overlays = Overlays::none();
        overlays.add(
            vec![InputEvent {
                at: start,
                kind: InputKind::Keys("A".into()),
                position: None,
            }],
            None,
        );
        let mut first = black(400, 200);
        overlays.draw(&mut first, start);
        let first_changed = changed(&first);
        assert!(first_changed > 0);
        assert_eq!(overlays.cached_label.as_ref().unwrap().text, "A");

        // Fading halfway should still draw the label at lower brightness.
        let mut fading = black(400, 200);
        overlays.draw(&mut fading, start + LABEL_HOLD + LABEL_FADE / 2);
        let peak_full = first.pixels().map(|p| p.0[0]).max().unwrap();
        let peak_fade = fading.pixels().map(|p| p.0[0]).max().unwrap();
        assert!(
            peak_fade > 40 && peak_fade < peak_full,
            "full={peak_full} fade={peak_fade}"
        );

        // New text invalidates the cached sprite and widens the drawn label.
        overlays.add(
            vec![InputEvent {
                at: start + ms(200),
                kind: InputKind::Keys("Ctrl Shift Alt 4".into()),
                position: None,
            }],
            None,
        );
        let mut wider = black(400, 200);
        overlays.draw(&mut wider, start + ms(200));
        assert_eq!(
            overlays.cached_label.as_ref().unwrap().text,
            "Ctrl Shift Alt 4"
        );
        assert!(changed(&wider) > first_changed);
    }

    #[test]
    fn bgra_overlays_match_rgba_pixel_for_pixel() {
        let start = Instant::now();
        let events = vec![
            InputEvent {
                at: start,
                kind: InputKind::Click,
                position: None,
            },
            InputEvent {
                at: start,
                kind: InputKind::Keys("⌘ ⇧ 4".into()),
                position: None,
            },
        ];
        let mut rgba_overlays = Overlays::none();
        let mut bgra_overlays = Overlays::none();
        assert!(!bgra_overlays.may_draw());
        rgba_overlays.add(events.clone(), Some((60, 50)));
        bgra_overlays.add(events, Some((60, 50)));
        assert!(bgra_overlays.may_draw());

        let mut rgba = RgbaImage::from_pixel(320, 180, Rgba([30, 80, 170, 255]));
        let bgra_data = [170, 80, 30, 255].repeat(320 * 180);
        let mut bgra = NativeFrame::from_raw(320, 180, ColorOrder::Bgra, bgra_data).unwrap();

        // Mid-fade, so the label is blended at partial alpha too.
        let at = start + LABEL_HOLD + ms(100);
        rgba_overlays.apply(&mut rgba, Some((60, 50)), start + ms(100));
        assert!(bgra_overlays.apply_native(&mut bgra, Some((60, 50)), start + ms(100)));
        rgba_overlays.apply(&mut rgba, None, at);
        assert!(bgra_overlays.apply_native(&mut bgra, None, at));
        assert_eq!(bgra.into_rgba(), rgba);

        // Once the ring and the label have faded, nothing is drawn and an
        // unchanged frame may be reused.
        let mut faded =
            NativeFrame::from_raw(320, 180, ColorOrder::Bgra, vec![0; 320 * 180 * 4]).unwrap();
        let late = start + LABEL_HOLD + LABEL_FADE + ms(1);
        assert!(!bgra_overlays.apply_native(&mut faded, None, late));
        assert!(!bgra_overlays.may_draw());
    }
}
