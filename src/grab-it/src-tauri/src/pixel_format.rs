use image::RgbaImage;
use rayon::prelude::*;

use crate::pixel_rows::{Across, Planes, Rows, blend_rows, convert_rows};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba,
    Nv12,
    Yuv420p,
}

impl PixelFormat {
    pub const fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Rgba => "rgba",
            Self::Nv12 => "nv12",
            Self::Yuv420p => "yuv420p",
        }
    }

    pub const fn frame_bytes(self, width: u32, height: u32) -> usize {
        let w = width as usize;
        let h = height as usize;
        match self {
            Self::Rgba => w * h * 4,
            Self::Nv12 | Self::Yuv420p => {
                let cw = w.div_ceil(2);
                let ch = h.div_ceil(2);
                w * h + 2 * cw * ch
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorOrder {
    Rgba,
    Bgra,
}

impl ColorOrder {
    #[inline(always)]
    pub const fn rgb_indices(self) -> (usize, usize, usize) {
        match self {
            Self::Rgba => (0, 1, 2),
            Self::Bgra => (2, 1, 0),
        }
    }

    #[inline(always)]
    pub const fn arrange(self, rgb: [u8; 3]) -> [u8; 3] {
        match self {
            Self::Rgba => rgb,
            Self::Bgra => [rgb[2], rgb[1], rgb[0]],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFrame {
    pub width: u32,
    pub height: u32,
    pub order: ColorOrder,
    pub data: Vec<u8>,
}

impl NativeFrame {
    pub fn from_raw(width: u32, height: u32, order: ColorOrder, data: Vec<u8>) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (data.len() == expected).then_some(Self {
            width,
            height,
            order,
            data,
        })
    }

    pub fn from_rgba(image: RgbaImage) -> Self {
        let (width, height) = image.dimensions();
        Self {
            width,
            height,
            order: ColorOrder::Rgba,
            data: image.into_raw(),
        }
    }

    pub const fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn into_rgba(mut self) -> RgbaImage {
        if self.order == ColorOrder::Bgra {
            for pixel in self.data.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
        }
        RgbaImage::from_raw(self.width, self.height, self.data)
            .expect("NativeFrame buffer matches width * height * 4")
    }
}

enum ScalePlan {
    Direct,
    Box2x,
    Area {
        x_spans: Vec<(usize, usize)>,
        y_spans: Vec<(usize, usize)>,
        scaled: Vec<u8>,
    },
    Bilinear {
        across: Vec<Across>,
        down: Vec<Across>,
        blended: Vec<u16>,
        scaled: Vec<u8>,
    },
}

pub struct FrameConverter {
    in_size: (u32, u32),
    out_size: (u32, u32),
    target: PixelFormat,
    plan: ScalePlan,
}

impl FrameConverter {
    pub fn new(in_size: (u32, u32), out_size: (u32, u32), target: PixelFormat) -> Self {
        debug_assert!(
            matches!(target, PixelFormat::Yuv420p | PixelFormat::Nv12),
            "FrameConverter outputs Yuv420p or Nv12, got {target:?}"
        );
        debug_assert!(
            out_size.0 >= 2
                && out_size.1 >= 2
                && out_size.0.is_multiple_of(2)
                && out_size.1.is_multiple_of(2),
            "4:2:0 output dimensions must be even and >= 2, got {out_size:?}"
        );
        let plan = build_scale_plan(in_size, out_size);
        Self {
            in_size,
            out_size,
            target,
            plan,
        }
    }

    pub const fn output_bytes(&self) -> usize {
        self.target.frame_bytes(self.out_size.0, self.out_size.1)
    }

    pub fn convert(&mut self, frame: &NativeFrame, out: &mut Vec<u8>) {
        debug_assert_eq!(frame.dimensions(), self.in_size);
        self.convert_pixels(&frame.data, frame.order, out);
    }

    pub fn convert_pixels(&mut self, pixels: &[u8], order: ColorOrder, out: &mut Vec<u8>) {
        let needed = self.output_bytes();
        if out.len() != needed {
            out.resize(needed, 0);
        }
        let (in_w, _) = self.in_size;
        let (out_w, out_h) = self.out_size;
        match &mut self.plan {
            ScalePlan::Direct => {
                convert_planes::<false>(
                    pixels,
                    in_w as usize * 4,
                    out_w as usize,
                    out_h as usize,
                    order,
                    self.target,
                    out,
                );
            }
            ScalePlan::Box2x => {
                convert_planes::<true>(
                    pixels,
                    in_w as usize * 4,
                    out_w as usize,
                    out_h as usize,
                    order,
                    self.target,
                    out,
                );
            }
            ScalePlan::Area {
                x_spans,
                y_spans,
                scaled,
            } => {
                scale_area(
                    pixels,
                    in_w as usize,
                    out_w as usize,
                    x_spans,
                    y_spans,
                    scaled,
                );
                convert_planes::<false>(
                    scaled,
                    out_w as usize * 4,
                    out_w as usize,
                    out_h as usize,
                    order,
                    self.target,
                    out,
                );
            }
            ScalePlan::Bilinear {
                across,
                down,
                blended,
                scaled,
            } => {
                let row = |at: usize| &pixels[at * in_w as usize * 4..][..in_w as usize * 4];
                for (out, step) in scaled.chunks_exact_mut(out_w as usize * 4).zip(&*down) {
                    let rows = [row(step.left), row(step.right)];
                    blend_rows(rows, step.weight, across, blended, out);
                }
                convert_planes::<false>(
                    scaled,
                    out_w as usize * 4,
                    out_w as usize,
                    out_h as usize,
                    order,
                    self.target,
                    out,
                );
            }
        }
    }
}

fn build_scale_plan(in_size: (u32, u32), out_size: (u32, u32)) -> ScalePlan {
    let (in_w, in_h) = in_size;
    let (out_w, out_h) = out_size;
    if in_w >= out_w && in_h >= out_h && in_w - out_w <= 1 && in_h - out_h <= 1 {
        return ScalePlan::Direct;
    }
    if in_w == out_w * 2 && in_h == out_h * 2 {
        return ScalePlan::Box2x;
    }
    let scaled = vec![0u8; out_w as usize * out_h as usize * 4];
    if in_w >= out_w * 2 && in_h >= out_h * 2 {
        let x_spans = (0..out_w as usize)
            .map(|dx| {
                let start = dx * in_w as usize / out_w as usize;
                let end = ((dx + 1) * in_w as usize / out_w as usize).max(start + 1);
                (start, end.min(in_w as usize))
            })
            .collect();
        let y_spans = (0..out_h as usize)
            .map(|dy| {
                let start = dy * in_h as usize / out_h as usize;
                let end = ((dy + 1) * in_h as usize / out_h as usize).max(start + 1);
                (start, end.min(in_h as usize))
            })
            .collect();
        ScalePlan::Area {
            x_spans,
            y_spans,
            scaled,
        }
    } else {
        ScalePlan::Bilinear {
            across: steps(in_w, out_w),
            down: steps(in_h, out_h),
            blended: vec![0; in_w as usize * 4],
            scaled,
        }
    }
}

fn steps(from: u32, to: u32) -> Vec<Across> {
    let last = from.saturating_sub(1) as usize;
    (0..to)
        .map(|at| {
            let source = ((f64::from(at) + 0.5) * f64::from(from) / f64::from(to) - 0.5)
                .clamp(0.0, last as f64);
            let left = source.floor() as usize;
            Across {
                left,
                right: (left + 1).min(last),
                weight: ((source - left as f64) * 256.0).round() as u32,
            }
        })
        .collect()
}

fn convert_planes<const HALVED: bool>(
    src: &[u8],
    src_stride: usize,
    width: usize,
    height: usize,
    order: ColorOrder,
    target: PixelFormat,
    out: &mut [u8],
) {
    let nv12 = target == PixelFormat::Nv12;
    let convert = match (order, nv12) {
        (ColorOrder::Bgra, false) => convert_rows::<true, false, HALVED>,
        (ColorOrder::Bgra, true) => convert_rows::<true, true, HALVED>,
        (ColorOrder::Rgba, false) => convert_rows::<false, false, HALVED>,
        (ColorOrder::Rgba, true) => convert_rows::<false, true, HALVED>,
    };
    let row_bytes = width * if HALVED { 8 } else { 4 };
    let row = |at: usize| &src[at * src_stride..][..row_bytes];
    let rows = |pair: usize| {
        if HALVED {
            let at = pair * 4;
            Rows {
                top: [row(at), row(at + 1)],
                bottom: [row(at + 2), row(at + 3)],
            }
        } else {
            let (top, bottom) = (row(pair * 2), row(pair * 2 + 1));
            Rows {
                top: [top; 2],
                bottom: [bottom; 2],
            }
        }
    };
    let (luma, chroma) = out.split_at_mut(width * height);
    let half = width / 2;
    let (first, second) = if nv12 {
        chroma.split_at_mut(width * (height / 2))
    } else {
        chroma.split_at_mut(half * (height / 2))
    };
    let mut second = second.chunks_exact_mut(half);
    let pairs = luma
        .chunks_exact_mut(width * 2)
        .zip(first.chunks_exact_mut(if nv12 { width } else { half }));
    for (pair, (luma, first)) in pairs.enumerate() {
        let (top, bottom) = luma.split_at_mut(width);
        let mut planes = Planes {
            top,
            bottom,
            chroma: [first, second.next().unwrap_or_default()],
        };
        convert(rows(pair), &mut planes);
    }
}

fn scale_area(
    src: &[u8],
    in_width: usize,
    out_width: usize,
    x_spans: &[(usize, usize)],
    y_spans: &[(usize, usize)],
    dst: &mut [u8],
) {
    let src_stride = in_width * 4;
    let dst_stride = out_width * 4;
    dst.par_chunks_mut(dst_stride)
        .zip(y_spans.par_iter())
        .for_each(|(dst_row, &(y0, y1))| {
            let rows = (y1 - y0) as u32;
            for (dx, &(x0, x1)) in x_spans.iter().enumerate() {
                let mut c0 = 0u32;
                let mut c1 = 0u32;
                let mut c2 = 0u32;
                for sy in y0..y1 {
                    let row = &src[sy * src_stride + x0 * 4..sy * src_stride + x1 * 4];
                    for px in row.as_chunks::<4>().0 {
                        c0 += u32::from(px[0]);
                        c1 += u32::from(px[1]);
                        c2 += u32::from(px[2]);
                    }
                }
                let count = rows * (x1 - x0) as u32;
                let half = count / 2;
                let out = &mut dst_row[dx * 4..dx * 4 + 4];
                out[0] = ((c0 + half) / count) as u8;
                out[1] = ((c1 + half) / count) as u8;
                out[2] = ((c2 + half) / count) as u8;
                out[3] = 255;
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
        (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8
    }

    fn rgb_to_uv(r: i32, g: i32, b: i32) -> (u8, u8) {
        let u = (((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128) as u8;
        let v = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128) as u8;
        (u, v)
    }

    fn solid_native(width: u32, height: u32, order: ColorOrder, rgb: [u8; 3]) -> NativeFrame {
        let [c0, c1, c2] = order.arrange(rgb);
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        for _ in 0..width * height {
            data.extend_from_slice(&[c0, c1, c2, 255]);
        }
        NativeFrame::from_raw(width, height, order, data).unwrap()
    }

    #[test]
    fn pixel_format_names_and_byte_counts_are_exact() {
        assert_eq!(PixelFormat::Rgba.ffmpeg_name(), "rgba");
        assert_eq!(PixelFormat::Nv12.ffmpeg_name(), "nv12");
        assert_eq!(PixelFormat::Yuv420p.ffmpeg_name(), "yuv420p");

        assert_eq!(PixelFormat::Rgba.frame_bytes(1920, 1080), 8_294_400);
        assert_eq!(PixelFormat::Nv12.frame_bytes(1920, 1080), 3_110_400);
        assert_eq!(PixelFormat::Yuv420p.frame_bytes(1920, 1080), 3_110_400);
        assert_eq!(PixelFormat::Rgba.frame_bytes(3840, 2160), 33_177_600);
    }

    #[test]
    fn native_frame_converts_bgra_to_opaque_rgba_and_preserves_rgba() {
        let bgra =
            NativeFrame::from_raw(2, 1, ColorOrder::Bgra, vec![10, 20, 30, 0, 40, 50, 60, 128])
                .unwrap();
        let rgba = bgra.into_rgba();
        assert_eq!(rgba.get_pixel(0, 0), &Rgba([30, 20, 10, 255]));
        assert_eq!(rgba.get_pixel(1, 0), &Rgba([60, 50, 40, 255]));

        let src = RgbaImage::from_pixel(2, 2, Rgba([12, 34, 56, 200]));
        let wrapped = NativeFrame::from_rgba(src.clone());
        assert_eq!(wrapped.order, ColorOrder::Rgba);
        assert_eq!(wrapped.into_rgba(), src);

        assert!(NativeFrame::from_raw(2, 2, ColorOrder::Bgra, vec![0; 12]).is_none());
    }

    #[test]
    fn bt709_rgb_to_yuv_matches_standard_reference_values() {
        assert_eq!(rgb_to_y(0, 0, 0), 16);
        assert_eq!(rgb_to_uv(0, 0, 0), (128, 128));
        assert_eq!(rgb_to_y(255, 255, 255), 235);
        assert_eq!(rgb_to_uv(255, 255, 255), (128, 128));
        for grey in 0..=255 {
            assert_eq!(rgb_to_uv(grey, grey, grey), (128, 128));
        }
        assert_eq!(rgb_to_y(255, 0, 0), 63);
        assert_eq!(rgb_to_uv(255, 0, 0), (102, 240));
        assert_eq!(rgb_to_y(0, 255, 0), 172);
        assert_eq!(rgb_to_uv(0, 255, 0), (42, 26));
        assert_eq!(rgb_to_y(0, 0, 255), 32);
        assert_eq!(rgb_to_uv(0, 0, 255), (240, 118));
    }

    #[test]
    fn bgra_and_rgba_produce_identical_yuv420p_and_nv12_planes() {
        let sizes = [
            ((16, 12), (16, 12)),
            ((17, 13), (16, 12)),
            ((32, 24), (16, 12)),
            ((48, 36), (16, 12)),
            ((24, 18), (16, 12)),
            ((1, 1), (2, 2)),
        ];
        for (in_size, out_size) in sizes {
            let mut rgba_data = Vec::with_capacity(in_size.0 as usize * in_size.1 as usize * 4);
            let mut bgra_data = Vec::with_capacity(rgba_data.capacity());
            for y in 0..in_size.1 {
                for x in 0..in_size.0 {
                    let r = ((x * 17 + y * 5) % 256) as u8;
                    let g = ((x * 3 + y * 23 + 40) % 256) as u8;
                    let b = ((x * 11 + y * 13 + 120) % 256) as u8;
                    rgba_data.extend_from_slice(&[r, g, b, 255]);
                    bgra_data.extend_from_slice(&[b, g, r, 0]);
                }
            }
            let rgba_frame =
                NativeFrame::from_raw(in_size.0, in_size.1, ColorOrder::Rgba, rgba_data).unwrap();
            let bgra_frame =
                NativeFrame::from_raw(in_size.0, in_size.1, ColorOrder::Bgra, bgra_data).unwrap();

            let mut conv_i420 = FrameConverter::new(in_size, out_size, PixelFormat::Yuv420p);
            let mut conv_nv12 = FrameConverter::new(in_size, out_size, PixelFormat::Nv12);

            let (mut i420_r, mut i420_b) = (Vec::new(), Vec::new());
            let (mut nv12_r, mut nv12_b) = (Vec::new(), Vec::new());
            conv_i420.convert(&rgba_frame, &mut i420_r);
            conv_i420.convert(&bgra_frame, &mut i420_b);
            conv_nv12.convert(&rgba_frame, &mut nv12_r);
            conv_nv12.convert(&bgra_frame, &mut nv12_b);

            assert_eq!(
                i420_r, i420_b,
                "yuv420p mismatch for {in_size:?}->{out_size:?}"
            );
            assert_eq!(
                nv12_r, nv12_b,
                "nv12 mismatch for {in_size:?}->{out_size:?}"
            );

            let y_len = out_size.0 as usize * out_size.1 as usize;
            let uv_len = y_len / 4;
            assert_eq!(&i420_r[..y_len], &nv12_r[..y_len]);
            let u_plane = &i420_r[y_len..y_len + uv_len];
            let v_plane = &i420_r[y_len + uv_len..];
            let uv_interleaved = &nv12_r[y_len..];
            for i in 0..uv_len {
                assert_eq!(uv_interleaved[i * 2], u_plane[i]);
                assert_eq!(uv_interleaved[i * 2 + 1], v_plane[i]);
            }
        }
    }

    #[test]
    fn solid_colours_survive_every_scaling_path_accurately() {
        let rgb = [210, 84, 36];
        let expected_y = rgb_to_y(210, 84, 36);
        let (expected_u, expected_v) = rgb_to_uv(210, 84, 36);
        for (in_size, out_size) in [
            ((8, 6), (8, 6)),
            ((16, 12), (8, 6)),
            ((24, 18), (8, 6)),
            ((12, 10), (8, 6)),
        ] {
            let frame = solid_native(in_size.0, in_size.1, ColorOrder::Bgra, rgb);
            let mut conv = FrameConverter::new(in_size, out_size, PixelFormat::Yuv420p);
            let mut out = Vec::new();
            conv.convert(&frame, &mut out);
            let y_len = out_size.0 as usize * out_size.1 as usize;
            let uv_len = y_len / 4;
            assert!(out[..y_len].iter().all(|&y| y == expected_y));
            assert!(out[y_len..y_len + uv_len].iter().all(|&u| u == expected_u));
            assert!(out[y_len + uv_len..].iter().all(|&v| v == expected_v));
        }
    }

    fn patterned_rgb(width: usize, height: usize) -> Vec<[i32; 3]> {
        (0..width * height)
            .map(|i| {
                let (x, y) = ((i % width) as i32, (i / width) as i32);
                [
                    (x * 37 + y * 11) % 256,
                    (x * 5 + y * 29 + 60) % 256,
                    (x * 13 + y * 7 + 200) % 256,
                ]
            })
            .collect()
    }

    fn reference_i420(pixels: &[[i32; 3]], width: usize, height: usize) -> Vec<u8> {
        let mut out: Vec<u8> = pixels.iter().map(|p| rgb_to_y(p[0], p[1], p[2])).collect();
        let (mut u, mut v) = (Vec::new(), Vec::new());
        for cy in 0..height / 2 {
            for cx in 0..width / 2 {
                let mut sum = [0; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = pixels[(cy * 2 + dy) * width + cx * 2 + dx];
                    for c in 0..3 {
                        sum[c] += p[c];
                    }
                }
                let (cu, cv) = rgb_to_uv((sum[0] + 2) >> 2, (sum[1] + 2) >> 2, (sum[2] + 2) >> 2);
                u.push(cu);
                v.push(cv);
            }
        }
        out.extend(u);
        out.extend(v);
        out
    }

    fn bgra_frame(pixels: &[[i32; 3]], width: u32, height: u32) -> NativeFrame {
        let data = pixels
            .iter()
            .flat_map(|p| [p[2] as u8, p[1] as u8, p[0] as u8, 255])
            .collect();
        NativeFrame::from_raw(width, height, ColorOrder::Bgra, data).unwrap()
    }

    #[test]
    fn scaling_between_sizes_matches_a_naive_bilinear_reference() {
        let ((in_w, in_h), (out_w, out_h)) = ((130usize, 74usize), (98usize, 56usize));
        let source = patterned_rgb(in_w, in_h);
        let (across, down) = (
            steps(in_w as u32, out_w as u32),
            steps(in_h as u32, out_h as u32),
        );
        let scaled: Vec<[i32; 3]> = down
            .iter()
            .flat_map(|y| across.iter().map(move |x| (x, y)))
            .map(|(x, y)| {
                [0, 1, 2].map(|c| {
                    let at = |px: usize, py: usize| source[py * in_w + px][c] as u32;
                    let mix =
                        |py: usize| at(x.left, py) * (256 - x.weight) + at(x.right, py) * x.weight;
                    let sum = mix(y.left) * (256 - y.weight) + mix(y.right) * y.weight;
                    ((sum + 32_768) >> 16) as i32
                })
            })
            .collect();
        let mut out = Vec::new();
        FrameConverter::new(
            (in_w as u32, in_h as u32),
            (out_w as u32, out_h as u32),
            PixelFormat::Yuv420p,
        )
        .convert(&bgra_frame(&source, in_w as u32, in_h as u32), &mut out);
        assert_eq!(out, reference_i420(&scaled, out_w, out_h));
    }

    #[test]
    fn every_pixel_matches_a_naive_reference_on_the_direct_and_2x_paths() {
        for (w, h) in [(34, 22), (2, 2), (64, 4), (100, 6)] {
            matches_the_reference(w, h);
        }
    }

    fn matches_the_reference(w: usize, h: usize) {
        let pixels = patterned_rgb(w, h);
        let mut out = Vec::new();
        FrameConverter::new(
            (w as u32, h as u32),
            (w as u32, h as u32),
            PixelFormat::Yuv420p,
        )
        .convert(&bgra_frame(&pixels, w as u32, h as u32), &mut out);
        assert_eq!(out, reference_i420(&pixels, w, h));

        let big = patterned_rgb(w * 2, h * 2);
        let halved: Vec<[i32; 3]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let mut sum = [0; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = big[(y * 2 + dy) * w * 2 + x * 2 + dx];
                    for c in 0..3 {
                        sum[c] += p[c];
                    }
                }
                sum.map(|s| (s + 2) >> 2)
            })
            .collect();
        let mut out = Vec::new();
        FrameConverter::new(
            ((w * 2) as u32, (h * 2) as u32),
            (w as u32, h as u32),
            PixelFormat::Yuv420p,
        )
        .convert(&bgra_frame(&big, (w * 2) as u32, (h * 2) as u32), &mut out);
        let expected = reference_i420(&halved, w, h);
        let y_len = w * h;
        assert_eq!(out[..y_len], expected[..y_len]);
        for (got, want) in out[y_len..].iter().zip(&expected[y_len..]) {
            assert!(got.abs_diff(*want) <= 1, "{got} vs {want}");
        }
    }
}
