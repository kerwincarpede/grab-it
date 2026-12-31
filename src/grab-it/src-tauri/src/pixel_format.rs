use image::RgbaImage;
use rayon::prelude::*;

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

#[inline(always)]
fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8
}

#[inline(always)]
fn rgb_to_uv(r: i32, g: i32, b: i32) -> (u8, u8) {
    let u = (((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128) as u8;
    let v = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128) as u8;
    (u, v)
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
        x_map: Vec<(usize, usize, u32)>,
        y_map: Vec<(usize, usize, u32)>,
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
        let (in_w, in_h) = self.in_size;
        let (out_w, out_h) = self.out_size;
        match &mut self.plan {
            ScalePlan::Direct => {
                let src_stride = in_w as usize * 4;
                convert_1to1(
                    pixels,
                    src_stride,
                    out_w as usize,
                    out_h as usize,
                    order,
                    self.target,
                    out,
                );
            }
            ScalePlan::Box2x => {
                convert_2x_box(
                    pixels,
                    in_w as usize,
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
                convert_1to1(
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
                x_map,
                y_map,
                scaled,
            } => {
                scale_bilinear(
                    pixels,
                    in_w as usize,
                    in_h as usize,
                    out_w as usize,
                    x_map,
                    y_map,
                    scaled,
                );
                convert_1to1(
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
        let max_x = in_w.saturating_sub(1) as usize;
        let max_y = in_h.saturating_sub(1) as usize;
        let x_map = (0..out_w as usize)
            .map(|dx| {
                let sx = ((dx as f64 + 0.5) * f64::from(in_w) / f64::from(out_w) - 0.5)
                    .clamp(0.0, max_x as f64);
                let x0 = sx.floor() as usize;
                let x1 = (x0 + 1).min(max_x);
                let fx = ((sx - x0 as f64) * 256.0).round() as u32;
                (x0 * 4, x1 * 4, fx)
            })
            .collect();
        let y_map = (0..out_h as usize)
            .map(|dy| {
                let sy = ((dy as f64 + 0.5) * f64::from(in_h) / f64::from(out_h) - 0.5)
                    .clamp(0.0, max_y as f64);
                let y0 = sy.floor() as usize;
                let y1 = (y0 + 1).min(max_y);
                let fy = ((sy - y0 as f64) * 256.0).round() as u32;
                (y0, y1, fy)
            })
            .collect();
        ScalePlan::Bilinear {
            x_map,
            y_map,
            scaled,
        }
    }
}

fn convert_1to1(
    src: &[u8],
    src_stride: usize,
    width: usize,
    height: usize,
    order: ColorOrder,
    target: PixelFormat,
    out: &mut [u8],
) {
    match (order, target) {
        (ColorOrder::Bgra, PixelFormat::Yuv420p) => {
            convert_1to1_impl::<true, false>(src, src_stride, width, height, out);
        }
        (ColorOrder::Bgra, PixelFormat::Nv12) => {
            convert_1to1_impl::<true, true>(src, src_stride, width, height, out);
        }
        (ColorOrder::Rgba, PixelFormat::Yuv420p) => {
            convert_1to1_impl::<false, false>(src, src_stride, width, height, out);
        }
        (ColorOrder::Rgba, PixelFormat::Nv12) => {
            convert_1to1_impl::<false, true>(src, src_stride, width, height, out);
        }
        _ => unreachable!("FrameConverter only outputs Yuv420p or Nv12"),
    }
}

fn for_each_chroma_row<const NV12: bool>(
    out: &mut [u8],
    width: usize,
    height: usize,
    row: impl Fn(usize, &mut [u8], &mut [u8], &mut [u8], &mut [u8]) + Sync,
) {
    let (y_plane, chroma) = out.split_at_mut(width * height);
    let y_rows = y_plane.par_chunks_mut(width * 2);
    if NV12 {
        y_rows
            .zip(chroma.par_chunks_mut(width))
            .enumerate()
            .for_each(|(cy, (ys, uv))| {
                let (y0, y1) = ys.split_at_mut(width);
                row(cy, y0, y1, uv, &mut []);
            });
    } else {
        let cw = width / 2;
        let (u, v) = chroma.split_at_mut(cw * (height / 2));
        y_rows
            .zip(u.par_chunks_mut(cw))
            .zip(v.par_chunks_mut(cw))
            .enumerate()
            .for_each(|(cy, ((ys, u), v))| {
                let (y0, y1) = ys.split_at_mut(width);
                row(cy, y0, y1, u, v);
            });
    }
}

#[inline(always)]
fn put_chroma<const NV12: bool>(cx: usize, rgb: (i32, i32, i32), c0: &mut [u8], c1: &mut [u8]) {
    let (u, v) = rgb_to_uv(rgb.0, rgb.1, rgb.2);
    if NV12 {
        c0[cx * 2] = u;
        c0[cx * 2 + 1] = v;
    } else {
        c0[cx] = u;
        c1[cx] = v;
    }
}

#[inline(always)]
fn rgb_at<const BGRA: bool>(row: &[u8], at: usize) -> (i32, i32, i32) {
    let (r, b) = if BGRA { (at + 2, at) } else { (at, at + 2) };
    (i32::from(row[r]), i32::from(row[at + 1]), i32::from(row[b]))
}

fn convert_1to1_impl<const BGRA: bool, const NV12: bool>(
    src: &[u8],
    src_stride: usize,
    width: usize,
    height: usize,
    out: &mut [u8],
) {
    let cw = width / 2;
    for_each_chroma_row::<NV12>(out, width, height, |cy, y0, y1, c0, c1| {
        let top = cy * 2 * src_stride;
        let row0 = &src[top..top + width * 4];
        let row1 = &src[top + src_stride..top + src_stride + width * 4];
        for cx in 0..cw {
            let p = cx * 8;
            let a = rgb_at::<BGRA>(row0, p);
            let b = rgb_at::<BGRA>(row0, p + 4);
            let c = rgb_at::<BGRA>(row1, p);
            let d = rgb_at::<BGRA>(row1, p + 4);
            y0[cx * 2] = rgb_to_y(a.0, a.1, a.2);
            y0[cx * 2 + 1] = rgb_to_y(b.0, b.1, b.2);
            y1[cx * 2] = rgb_to_y(c.0, c.1, c.2);
            y1[cx * 2 + 1] = rgb_to_y(d.0, d.1, d.2);
            let avg = |s: i32| (s + 2) >> 2;
            let rgb = (
                avg(a.0 + b.0 + c.0 + d.0),
                avg(a.1 + b.1 + c.1 + d.1),
                avg(a.2 + b.2 + c.2 + d.2),
            );
            put_chroma::<NV12>(cx, rgb, c0, c1);
        }
    });
}

fn convert_2x_box(
    src: &[u8],
    in_width: usize,
    out_width: usize,
    out_height: usize,
    order: ColorOrder,
    target: PixelFormat,
    out: &mut [u8],
) {
    match (order, target) {
        (ColorOrder::Bgra, PixelFormat::Yuv420p) => {
            convert_2x_box_impl::<true, false>(src, in_width, out_width, out_height, out);
        }
        (ColorOrder::Bgra, PixelFormat::Nv12) => {
            convert_2x_box_impl::<true, true>(src, in_width, out_width, out_height, out);
        }
        (ColorOrder::Rgba, PixelFormat::Yuv420p) => {
            convert_2x_box_impl::<false, false>(src, in_width, out_width, out_height, out);
        }
        (ColorOrder::Rgba, PixelFormat::Nv12) => {
            convert_2x_box_impl::<false, true>(src, in_width, out_width, out_height, out);
        }
        _ => unreachable!("FrameConverter only outputs Yuv420p or Nv12"),
    }
}

#[inline(always)]
fn sum_2x2<const BGRA: bool>(top: &[u8], bottom: &[u8], at: usize) -> (i32, i32, i32) {
    let a = rgb_at::<BGRA>(top, at);
    let b = rgb_at::<BGRA>(top, at + 4);
    let c = rgb_at::<BGRA>(bottom, at);
    let d = rgb_at::<BGRA>(bottom, at + 4);
    (
        a.0 + b.0 + c.0 + d.0,
        a.1 + b.1 + c.1 + d.1,
        a.2 + b.2 + c.2 + d.2,
    )
}

fn convert_2x_box_impl<const BGRA: bool, const NV12: bool>(
    src: &[u8],
    in_width: usize,
    out_width: usize,
    out_height: usize,
    out: &mut [u8],
) {
    let src_stride = in_width * 4;
    let row_bytes = out_width * 8;
    let cw = out_width / 2;
    for_each_chroma_row::<NV12>(out, out_width, out_height, |cy, y0, y1, c0, c1| {
        let row = |k: usize| {
            let start = (cy * 4 + k) * src_stride;
            &src[start..start + row_bytes]
        };
        let (s0, s1, s2, s3) = (row(0), row(1), row(2), row(3));
        for cx in 0..cw {
            let p = cx * 16;
            let a = sum_2x2::<BGRA>(s0, s1, p);
            let b = sum_2x2::<BGRA>(s0, s1, p + 8);
            let c = sum_2x2::<BGRA>(s2, s3, p);
            let d = sum_2x2::<BGRA>(s2, s3, p + 8);
            let avg = |s: i32| (s + 2) >> 2;
            y0[cx * 2] = rgb_to_y(avg(a.0), avg(a.1), avg(a.2));
            y0[cx * 2 + 1] = rgb_to_y(avg(b.0), avg(b.1), avg(b.2));
            y1[cx * 2] = rgb_to_y(avg(c.0), avg(c.1), avg(c.2));
            y1[cx * 2 + 1] = rgb_to_y(avg(d.0), avg(d.1), avg(d.2));
            let avg16 = |s: i32| (s + 8) >> 4;
            let rgb = (
                avg16(a.0 + b.0 + c.0 + d.0),
                avg16(a.1 + b.1 + c.1 + d.1),
                avg16(a.2 + b.2 + c.2 + d.2),
            );
            put_chroma::<NV12>(cx, rgb, c0, c1);
        }
    });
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

fn scale_bilinear(
    src: &[u8],
    in_width: usize,
    in_height: usize,
    out_width: usize,
    x_map: &[(usize, usize, u32)],
    y_map: &[(usize, usize, u32)],
    dst: &mut [u8],
) {
    if in_width == 0 || in_height == 0 {
        return;
    }
    let src_stride = in_width * 4;
    let dst_stride = out_width * 4;
    dst.par_chunks_mut(dst_stride)
        .zip(y_map.par_iter())
        .for_each(|(dst_row, &(y0, y1, fy))| {
            let inv_fy = 256 - fy;
            let row0 = &src[y0 * src_stride..(y0 + 1) * src_stride];
            let row1 = &src[y1 * src_stride..(y1 + 1) * src_stride];
            for (dx, &(x0, x1, fx)) in x_map.iter().enumerate() {
                let inv_fx = 256 - fx;
                let out = &mut dst_row[dx * 4..dx * 4 + 4];
                for c in 0..3 {
                    let top = u32::from(row0[x0 + c]) * inv_fx + u32::from(row0[x1 + c]) * fx;
                    let bot = u32::from(row1[x0 + c]) * inv_fx + u32::from(row1[x1 + c]) * fx;
                    out[c] = ((top * inv_fy + bot * fy + 32_768) >> 16) as u8;
                }
                out[3] = 255;
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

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
    fn every_pixel_matches_a_naive_reference_on_the_direct_and_2x_paths() {
        let (w, h) = (34, 22);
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
