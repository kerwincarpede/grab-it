use std::collections::HashSet;

use image::RgbaImage;
use rxing::{
    BarcodeFormat, BinaryBitmap, DecodeHints, Luma8LuminanceSource, MultiFormatReader, RXingResult,
    Reader, common::HybridBinarizer,
};
use serde::Serialize;

use crate::clear_background::{on_paper, papers};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Code {
    pub format: String,
    pub value: String,
    pub is_link: bool,
}

impl Code {
    pub fn new(format: impl Into<String>, value: impl Into<String>) -> Self {
        let value = value.into();
        Self {
            format: format.into(),
            is_link: is_link(&value),
            value,
        }
    }
}

pub fn decode(image: &RgbaImage) -> Vec<Code> {
    let papers = papers(image);
    if papers.is_empty() {
        return decode_opaque(image);
    }
    let mut codes: Vec<Code> = Vec::new();
    for paper in papers {
        let sheet = image::DynamicImage::ImageRgb8(on_paper(image, paper)).into_rgba8();
        for code in decode_opaque(&sheet) {
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
    }
    codes
}

fn decode_opaque(image: &RgbaImage) -> Vec<Code> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Vec::new();
    }
    #[cfg(target_os = "macos")]
    if let Some(Ok(codes)) = mac::decode(image)
        && !codes.is_empty()
    {
        return codes;
    }
    decode_with_rxing(image)
}

const MAXICODE_SMALLEST: u32 = 33;
const SMALL_FORMATS: [BarcodeFormat; 20] = [
    BarcodeFormat::AZTEC,
    BarcodeFormat::CODABAR,
    BarcodeFormat::CODE_39,
    BarcodeFormat::CODE_93,
    BarcodeFormat::CODE_128,
    BarcodeFormat::DATA_MATRIX,
    BarcodeFormat::EAN_8,
    BarcodeFormat::EAN_13,
    BarcodeFormat::ITF,
    BarcodeFormat::PDF_417,
    BarcodeFormat::QR_CODE,
    BarcodeFormat::MICRO_QR_CODE,
    BarcodeFormat::RECTANGULAR_MICRO_QR_CODE,
    BarcodeFormat::RSS_14,
    BarcodeFormat::RSS_EXPANDED,
    BarcodeFormat::TELEPEN,
    BarcodeFormat::UPC_A,
    BarcodeFormat::UPC_E,
    BarcodeFormat::UPC_EAN_EXTENSION,
    BarcodeFormat::DXFilmEdge,
];

fn decode_with_rxing(image: &RgbaImage) -> Vec<Code> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let mut luma = image::imageops::grayscale(image).into_raw();
    let mut covered: Vec<Area> = Vec::new();
    let mut found: Vec<((i64, i64), Code)> = Vec::new();
    loop {
        let mut fresh = Vec::new();
        for result in detect_codes(&luma, width, height) {
            let code = Code::new(format_name(result.getBarcodeFormat()), result.getText());
            let area = code_area(&luma, width, height, &result);
            let known = match &area {
                Some(area) => covered.iter().any(|seen| seen.holds_centre_of(area)),
                None => found.iter().any(|(_, seen)| *seen == code),
            };
            if !known {
                let at = area.map_or_else(
                    || top_left(&result),
                    |area| (i64::from(area.left), i64::from(area.top)),
                );
                fresh.push((area, at, code));
            }
        }
        let found_more = !fresh.is_empty();
        for (area, at, code) in fresh {
            if let Some(area) = area {
                paint_out(&mut luma, width, &area);
                covered.push(area);
            }
            found.push((at, code));
        }
        if !found_more || found.len() < 2 {
            return sort_and_dedup(found);
        }
    }
}

fn detect_codes(luma: &[u8], width: u32, height: u32) -> Vec<RXingResult> {
    let mut hints = DecodeHints {
        AlsoInverted: Some(true),
        PossibleFormats: (width.min(height) < MAXICODE_SMALLEST).then(|| SMALL_FORMATS.into()),
        ..DecodeHints::default()
    };
    rxing::helpers::detect_multiple_in_luma_with_hints(luma.to_vec(), width, height, &mut hints)
        .unwrap_or_default()
        .into_iter()
        .filter(|result| {
            !result.getText().trim().is_empty()
                && (is_2d_format(result.getBarcodeFormat())
                    || validate_1d_result(luma, width, height, result))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl Area {
    fn holds_centre_of(&self, other: &Self) -> bool {
        let (x, y) = (
            u32::midpoint(other.left, other.right),
            u32::midpoint(other.top, other.bottom),
        );
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

fn code_area(luma: &[u8], width: u32, height: u32, result: &RXingResult) -> Option<Area> {
    let points = result.getPoints();
    let first = points.first()?;
    let (mut left, mut right) = (first.x, first.x);
    let (mut top, mut bottom) = (first.y, first.y);
    for point in points {
        (left, right) = (left.min(point.x), right.max(point.x));
        (top, bottom) = (top.min(point.y), bottom.max(point.y));
    }
    if ![left, right, top, bottom]
        .iter()
        .all(|edge| edge.is_finite())
    {
        return None;
    }
    if !is_2d_format(result.getBarcodeFormat()) {
        return bars_area(
            luma,
            width,
            height,
            (first.x, first.y),
            right - left >= bottom - top,
        );
    }
    let margin = if is_qr_format(result.getBarcodeFormat()) {
        finder_margin(luma, width, height, (first.x, first.y))
    } else {
        CORNER_MARGIN
    };
    let area = Area {
        left: (left - margin).max(0.0) as u32,
        top: (top - margin).max(0.0) as u32,
        right: ((right + margin).max(0.0) as u32).min(width),
        bottom: ((bottom + margin).max(0.0) as u32).min(height),
    };
    (area.left < area.right && area.top < area.bottom).then_some(area)
}

fn finder_margin(luma: &[u8], width: u32, height: u32, (x, y): (f32, f32)) -> f32 {
    let x = (x.max(0.0) as usize).min(width as usize - 1);
    let y = (y.max(0.0) as usize).min(height as usize - 1);
    let row = &luma[y * width as usize..][..width as usize];
    let like_centre = |shade: &&u8| shade.abs_diff(row[x]) < 64;
    let before = row[..x].iter().rev().take_while(like_centre).count();
    let after = row[x..].iter().take_while(like_centre).count();
    before.min(after) as f32 / FINDER_HALF_CENTRE_MODULES * FINDER_EDGE_MODULES + CORNER_MARGIN
}

fn bars_area(
    luma: &[u8],
    width: u32,
    height: u32,
    (x, y): (f32, f32),
    horizontal: bool,
) -> Option<Area> {
    let (along, across) = if horizontal { (x, y) } else { (y, x) };
    let (length, sides) = if horizontal {
        (width, height)
    } else {
        (height, width)
    };
    let at = (across.max(0.0) as u32).min(sides.checked_sub(1)?);
    let pixel = |along: u32, across: u32| {
        let (x, y) = if horizontal {
            (along, across)
        } else {
            (across, along)
        };
        luma[y as usize * width as usize + x as usize]
    };
    let line: Vec<u8> = (0..length).map(|along| pixel(along, at)).collect();
    let (from, to) = bar_extent(&line, along.max(0.0) as usize)?;
    let bars = &line[from as usize..to as usize];
    let middle = u8::midpoint(*bars.iter().min()?, *bars.iter().max()?);
    let same_bars = |across: &u32| {
        let differ = (from..to)
            .filter(|&along| (pixel(along, *across) > middle) != (line[along as usize] > middle))
            .count();
        differ * 10 <= bars.len()
    };
    let start = at - (0..at).rev().take_while(same_bars).count() as u32;
    let end = at + 1 + (at + 1..sides).take_while(same_bars).count() as u32;
    Some(if horizontal {
        Area {
            left: from,
            top: start,
            right: to,
            bottom: end,
        }
    } else {
        Area {
            left: start,
            top: from,
            right: end,
            bottom: to,
        }
    })
}

fn paint_out(luma: &mut [u8], width: u32, area: &Area) {
    let at = |x: u32, y: u32| y as usize * width as usize + x as usize;
    let mut edge: Vec<u8> = (area.left..area.right)
        .flat_map(|x| [at(x, area.top), at(x, area.bottom - 1)])
        .chain((area.top..area.bottom).flat_map(|y| [at(area.left, y), at(area.right - 1, y)]))
        .map(|pixel| luma[pixel])
        .collect();
    edge.sort_unstable();
    let paper = edge[edge.len() / 2];
    for y in area.top..area.bottom {
        luma[at(area.left, y)..at(area.right, y)].fill(paper);
    }
}

fn is_qr_format(format: &BarcodeFormat) -> bool {
    matches!(
        format,
        BarcodeFormat::QR_CODE
            | BarcodeFormat::MICRO_QR_CODE
            | BarcodeFormat::RECTANGULAR_MICRO_QR_CODE
    )
}

fn is_2d_format(format: &BarcodeFormat) -> bool {
    matches!(
        format,
        BarcodeFormat::QR_CODE
            | BarcodeFormat::MICRO_QR_CODE
            | BarcodeFormat::RECTANGULAR_MICRO_QR_CODE
            | BarcodeFormat::AZTEC
            | BarcodeFormat::DATA_MATRIX
            | BarcodeFormat::PDF_417
            | BarcodeFormat::MAXICODE
    )
}

const BAND_OFFSETS: [i32; 11] = [-20, -16, -12, -8, -4, 0, 4, 8, 12, 16, 20];
const BAND_THICKNESS: u32 = 3;
const MIN_CONTIGUOUS_BANDS: usize = 3;
const CORNER_MARGIN: f32 = 2.0;
const FINDER_HALF_CENTRE_MODULES: f32 = 1.5;
const FINDER_EDGE_MODULES: f32 = 3.5;
const NARROW_SAMPLE: usize = 8;
const QUIET_MODULES: usize = 10;

fn validate_1d_result(luma: &[u8], width: u32, height: u32, result: &RXingResult) -> bool {
    let text = result.getText();
    if text.trim().is_empty() {
        return false;
    }
    let points = result.getPoints();
    if points.len() < 2 {
        return false;
    }
    let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
    for point in points {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    if !min_x.is_finite() || !max_x.is_finite() || !min_y.is_finite() || !max_y.is_finite() {
        return false;
    }

    let format = *result.getBarcodeFormat();
    let dx = max_x - min_x;
    let dy = max_y - min_y;
    let horizontal = dx >= dy;
    let seed = points[0];
    let (low, high, length) = if horizontal {
        (min_x, max_x, width)
    } else {
        (min_y, max_y, height)
    };
    let (across, sides) = if horizontal {
        ((min_y + max_y) * 0.5, height)
    } else {
        ((min_x + max_x) * 0.5, width)
    };
    let centre = across.round() as i32;
    let pad = (((high - low).max(0.0) as u32) / 4).max(32);
    let found = (
        (low.floor().max(0.0) as u32).saturating_sub(pad),
        (high.ceil().max(0.0) as u32)
            .saturating_add(pad)
            .min(length),
    );
    let line = |at: u32, (from, to): (u32, u32)| {
        if horizontal {
            extract_horizontal_band(luma, width, from, to, at)
        } else {
            extract_vertical_band_transposed(luma, width, from, to, at)
        }
    };
    let whole = (centre >= 1 && centre + 1 < sides as i32)
        .then(|| line(centre as u32 - 1, (0, length)))
        .and_then(|lines| {
            let middle = &lines[length as usize..2 * length as usize];
            let seed = if horizontal { seed.x } else { seed.y };
            bar_extent(middle, seed.max(0.0) as usize)
        });

    for (from, to) in [whole, Some(found)].into_iter().flatten() {
        if from >= to {
            continue;
        }
        let mut run = 0usize;
        for offset in BAND_OFFSETS {
            let at = centre + offset;
            if at < 1 || at + 1 >= sides as i32 {
                run = 0;
                continue;
            }
            let band = line((at - 1) as u32, (from, to));
            if decode_band_matches(band, to - from, BAND_THICKNESS, format, text) {
                run += 1;
                if run >= MIN_CONTIGUOUS_BANDS {
                    return true;
                }
            } else {
                run = 0;
            }
        }
    }

    false
}

fn bar_extent(line: &[u8], seed: usize) -> Option<(u32, u32)> {
    let (dark, light) = (*line.iter().min()?, *line.iter().max()?);
    let middle = u8::midpoint(dark, light);
    let runs: Vec<(usize, usize)> = line
        .chunk_by(|a, b| (*a > middle) == (*b > middle))
        .scan(0, |start, run| {
            let from = *start;
            *start += run.len();
            Some((from, *start))
        })
        .collect();
    let inside = runs.iter().position(|&(_, to)| seed < to)?;
    let near = &runs[inside.saturating_sub(NARROW_SAMPLE)..runs.len().min(inside + NARROW_SAMPLE)];
    let mut widths: Vec<usize> = near.iter().map(|(from, to)| to - from).collect();
    widths.sort_unstable();
    let quiet = widths[widths.len() / 4] * QUIET_MODULES;
    let is_quiet = |&&(from, to): &&(usize, usize)| to - from >= quiet;
    let before = runs[..inside].iter().rev().find(is_quiet);
    let after = runs[inside..].iter().find(is_quiet);
    Some((
        before.map_or(0, |&(from, to)| from.max(to - quiet)) as u32,
        after.map_or(line.len(), |&(from, to)| to.min(from + quiet)) as u32,
    ))
}

fn extract_horizontal_band(luma: &[u8], width: u32, x0: u32, x1: u32, y_start: u32) -> Vec<u8> {
    let band_w = (x1 - x0) as usize;
    let stride = width as usize;
    let mut band = Vec::with_capacity(band_w * BAND_THICKNESS as usize);
    for row in 0..BAND_THICKNESS {
        let row_start = (y_start + row) as usize * stride + x0 as usize;
        band.extend_from_slice(&luma[row_start..row_start + band_w]);
    }
    band
}

fn extract_vertical_band_transposed(
    luma: &[u8],
    width: u32,
    y0: u32,
    y1: u32,
    x_start: u32,
) -> Vec<u8> {
    let band_len = (y1 - y0) as usize;
    let stride = width as usize;
    let mut band = Vec::with_capacity(band_len * BAND_THICKNESS as usize);
    for col in 0..BAND_THICKNESS {
        let x = (x_start + col) as usize;
        for y in y0..y1 {
            band.push(luma[y as usize * stride + x]);
        }
    }
    band
}

fn decode_band_matches(
    band: Vec<u8>,
    width: u32,
    height: u32,
    format: BarcodeFormat,
    expected_text: &str,
) -> bool {
    let Ok(source) = Luma8LuminanceSource::new(band, width, height) else {
        return false;
    };
    let mut bitmap = BinaryBitmap::new(HybridBinarizer::new(source));
    let hints = DecodeHints {
        PossibleFormats: Some(HashSet::from([format])),
        AlsoInverted: Some(true),
        TryHarder: Some(false),
        ..DecodeHints::default()
    };
    let mut reader = MultiFormatReader::default();
    reader
        .decode_with_hints(&mut bitmap, &hints)
        .is_ok_and(|res| res.getBarcodeFormat() == &format && res.getText() == expected_text)
}

fn sort_and_dedup(mut found: Vec<((i64, i64), Code)>) -> Vec<Code> {
    found.sort_by_key(|((x, y), _)| (y / 32, *x));
    let mut codes: Vec<Code> = Vec::with_capacity(found.len());
    for (_, code) in found {
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

fn top_left(result: &RXingResult) -> (i64, i64) {
    let points = result.getPoints();
    let min = |pick: fn(&rxing::Point) -> f32| {
        points
            .iter()
            .map(pick)
            .fold(f32::INFINITY, f32::min)
            .clamp(0.0, i64::MAX as f32) as i64
    };
    if points.is_empty() {
        return (0, 0);
    }
    (min(|point| point.x), min(|point| point.y))
}

fn format_name(format: &BarcodeFormat) -> String {
    match format {
        BarcodeFormat::QR_CODE => "QR code",
        BarcodeFormat::MICRO_QR_CODE => "Micro QR code",
        BarcodeFormat::RECTANGULAR_MICRO_QR_CODE => "rMQR code",
        BarcodeFormat::AZTEC => "Aztec",
        BarcodeFormat::DATA_MATRIX => "Data Matrix",
        BarcodeFormat::PDF_417 => "PDF417",
        BarcodeFormat::MAXICODE => "MaxiCode",
        BarcodeFormat::CODABAR => "Codabar",
        BarcodeFormat::CODE_39 => "Code 39",
        BarcodeFormat::CODE_93 => "Code 93",
        BarcodeFormat::CODE_128 => "Code 128",
        BarcodeFormat::EAN_8 => "EAN-8",
        BarcodeFormat::EAN_13 => "EAN-13",
        BarcodeFormat::ITF => "ITF",
        BarcodeFormat::RSS_14 => "GS1 DataBar",
        BarcodeFormat::RSS_EXPANDED => "GS1 DataBar Expanded",
        BarcodeFormat::TELEPEN => "Telepen",
        BarcodeFormat::UPC_A => "UPC-A",
        BarcodeFormat::UPC_E => "UPC-E",
        BarcodeFormat::UPC_EAN_EXTENSION => "UPC/EAN extension",
        BarcodeFormat::DXFilmEdge => "DX film edge",
        _ => "Barcode",
    }
    .to_owned()
}

#[cfg(any(target_os = "macos", test))]
fn vision_format_name(symbology: &str) -> String {
    match symbology {
        "VNBarcodeSymbologyQR" => "QR code",
        "VNBarcodeSymbologyMicroQR" => "Micro QR code",
        "VNBarcodeSymbologyAztec" => "Aztec",
        "VNBarcodeSymbologyDataMatrix" => "Data Matrix",
        "VNBarcodeSymbologyPDF417" | "VNBarcodeSymbologyMicroPDF417" => "PDF417",
        "VNBarcodeSymbologyCodabar" => "Codabar",
        "VNBarcodeSymbologyCode39"
        | "VNBarcodeSymbologyCode39Checksum"
        | "VNBarcodeSymbologyCode39FullASCII"
        | "VNBarcodeSymbologyCode39FullASCIIChecksum" => "Code 39",
        "VNBarcodeSymbologyCode93" | "VNBarcodeSymbologyCode93i" => "Code 93",
        "VNBarcodeSymbologyCode128" => "Code 128",
        "VNBarcodeSymbologyEAN8" => "EAN-8",
        "VNBarcodeSymbologyEAN13" => "EAN-13",
        "VNBarcodeSymbologyI2of5"
        | "VNBarcodeSymbologyI2of5Checksum"
        | "VNBarcodeSymbologyITF14" => "ITF",
        "VNBarcodeSymbologyGS1DataBar" | "VNBarcodeSymbologyGS1DataBarLimited" => "GS1 DataBar",
        "VNBarcodeSymbologyGS1DataBarExpanded" => "GS1 DataBar Expanded",
        "VNBarcodeSymbologyUPCE" => "UPC-E",
        _ => "Barcode",
    }
    .to_owned()
}

#[cfg(target_os = "macos")]
mod mac {
    use image::RgbaImage;
    use objc2::{AnyThread, rc::autoreleasepool, runtime::AnyClass};
    use objc2_core_foundation::CFData;
    use objc2_core_graphics::{
        CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
        CGImageAlphaInfo,
    };
    use objc2_foundation::{NSArray, NSDictionary};
    use objc2_vision::{VNDetectBarcodesRequest, VNImageRequestHandler, VNRequest};

    use super::{Code, sort_and_dedup, vision_format_name};

    pub fn decode(image: &RgbaImage) -> Option<Result<Vec<Code>, String>> {
        AnyClass::get(c"VNDetectBarcodesRequest")?;
        Some(autoreleasepool(|_| detect(image)))
    }

    fn cg_image(image: &RgbaImage) -> Result<objc2_core_foundation::CFRetained<CGImage>, String> {
        let (width, height) = image.dimensions();
        let (w, h) = (width as usize, height as usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for pixel in image.pixels() {
            rgb.extend_from_slice(&pixel.0[..3]);
        }
        let data = CFData::from_bytes(&rgb);
        let provider = CGDataProvider::with_cf_data(Some(&data))
            .ok_or("could not hand the image to Vision")?;
        let space = CGColorSpace::new_device_rgb().ok_or("no RGB colour space")?;
        unsafe {
            CGImage::new(
                w,
                h,
                8,
                24,
                w * 3,
                Some(&space),
                CGBitmapInfo(CGImageAlphaInfo::None.0),
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
        .ok_or_else(|| "could not make an image for Vision".to_owned())
    }

    fn detect(image: &RgbaImage) -> Result<Vec<Code>, String> {
        let (w, h) = image.dimensions();
        let (wf, hf) = (f64::from(w), f64::from(h));
        let cg_image = cg_image(image)?;

        let request = unsafe { VNDetectBarcodesRequest::new() };
        let handler = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                &cg_image,
                &NSDictionary::new(),
            )
        };
        let requests: &VNRequest = &request;
        handler
            .performRequests_error(&NSArray::from_slice(&[requests]))
            .map_err(|err| err.localizedDescription().to_string())?;

        let Some(observations) = (unsafe { request.results() }) else {
            return Ok(Vec::new());
        };
        let mut found: Vec<((i64, i64), Code)> = Vec::new();
        for observation in observations.iter() {
            let Some(payload) = (unsafe { observation.payloadStringValue() }) else {
                continue;
            };
            let value = payload.to_string();
            if value.trim().is_empty() {
                continue;
            }
            let symbology = unsafe { observation.symbology() }.to_string();
            let bbox = unsafe { observation.boundingBox() };
            let x = (bbox.origin.x * wf).floor().clamp(0.0, wf) as i64;
            let y = ((1.0 - (bbox.origin.y + bbox.size.height)) * hf)
                .floor()
                .clamp(0.0, hf) as i64;
            found.push(((x, y), Code::new(vision_format_name(&symbology), value)));
        }
        Ok(sort_and_dedup(found))
    }
}

pub fn is_link(value: &str) -> bool {
    let value = value.trim();
    let lower = value.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    match rest {
        Some(rest) => !rest.is_empty() && !value.chars().any(char::is_whitespace),
        None => false,
    }
}

pub fn values(codes: &[Code]) -> String {
    codes
        .iter()
        .map(|code| code.value.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{Rgba, imageops};
    use rxing::{MultiFormatWriter, Writer};

    pub fn draw(value: &str, format: BarcodeFormat, width: u32, height: u32) -> RgbaImage {
        let matrix = MultiFormatWriter
            .encode(value, &format, width as i32, height as i32)
            .expect("rxing could not draw the code");
        RgbaImage::from_fn(matrix.width(), matrix.height(), |x, y| {
            if matrix.get(x, y) {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255, 255, 255, 255])
            }
        })
    }

    pub fn canvas(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_pixel(width, height, Rgba([255, 255, 255, 255]))
    }

    #[test]
    fn reads_a_qr_code() {
        let image = draw(
            "https://example.com/a?b=1",
            BarcodeFormat::QR_CODE,
            240,
            240,
        );
        assert_eq!(
            decode(&image),
            vec![Code {
                format: "QR code".into(),
                value: "https://example.com/a?b=1".into(),
                is_link: true,
            }]
        );
    }

    #[test]
    fn reads_a_code_128_barcode() {
        let image = draw("GRAB-IT 0043", BarcodeFormat::CODE_128, 480, 120);
        assert_eq!(
            decode(&image),
            vec![Code {
                format: "Code 128".into(),
                value: "GRAB-IT 0043".into(),
                is_link: false,
            }]
        );
    }

    #[test]
    fn reads_a_code_drawn_light_on_dark() {
        let mut image = draw("inverted", BarcodeFormat::QR_CODE, 240, 240);
        imageops::invert(&mut image);
        let values: Vec<_> = decode(&image).into_iter().map(|code| code.value).collect();
        assert_eq!(values, ["inverted"]);
    }

    #[test]
    fn reads_codes_on_a_clear_background() {
        for (format, width, height) in [
            (BarcodeFormat::QR_CODE, 240, 240),
            (BarcodeFormat::CODE_128, 480, 120),
        ] {
            let mut image = draw("clear", format, width, height);
            for pixel in image.pixels_mut() {
                *pixel = Rgba([0, 0, 0, 255 - pixel.0[0]]);
            }
            let wanted = [Code::new(format_name(&format), "clear")];
            assert_eq!(decode(&image), wanted, "{format}");
            for pixel in image.pixels_mut() {
                let [.., alpha] = pixel.0;
                *pixel = Rgba([alpha, alpha, alpha, alpha]);
            }
            assert_eq!(decode(&image), wanted, "white {format}");
        }
    }

    #[test]
    fn reads_several_codes_in_reading_order() {
        let mut image = canvas(1100, 420);
        let qr = draw("first", BarcodeFormat::QR_CODE, 260, 260);
        let bar = draw("second", BarcodeFormat::CODE_128, 440, 140);
        imageops::overlay(&mut image, &qr, 40, 60);
        imageops::overlay(&mut image, &bar, 600, 120);
        let codes = decode(&image);
        let found: Vec<_> = codes
            .iter()
            .map(|code| (code.format.as_str(), code.value.as_str()))
            .collect();
        assert_eq!(found, [("QR code", "first"), ("Code 128", "second")]);
        assert_eq!(values(&codes), "first\nsecond");
    }

    #[test]
    fn an_image_without_codes_has_none() {
        assert!(decode(&canvas(300, 200)).is_empty());
        let mut shapes = RgbaImage::from_fn(300, 200, |x, _| {
            let shade = 120 + (x * 120 / 300) as u8;
            Rgba([shade, shade, shade, 255])
        });
        imageops::overlay(
            &mut shapes,
            &RgbaImage::from_pixel(120, 60, Rgba([20, 20, 20, 255])),
            90,
            70,
        );
        assert!(decode(&shapes).is_empty());
        assert!(decode(&RgbaImage::new(0, 0)).is_empty());
    }

    fn ring_icons(height: u32, rings: u32, thickness: f32) -> RgbaImage {
        let pitch = 48;
        RgbaImage::from_fn(5 * pitch, height, |x, y| {
            let across = (x % pitch) as f32 - pitch as f32 / 2.0;
            let down = y as f32 - height as f32 / 2.0;
            let ring = (across.hypot(down) / thickness) as u32;
            let shade = if ring < 2 * rings && ring.is_multiple_of(2) {
                230
            } else {
                20
            };
            Rgba([shade, shade, shade, 255])
        })
    }

    #[test]
    fn a_thin_strip_of_ring_icons_is_read_without_a_crash() {
        for height in 14..=32 {
            for rings in 3..=5 {
                for tenths in 10..=20 {
                    let strip = ring_icons(height, rings, tenths as f32 / 10.0);
                    for image in [imageops::rotate90(&strip), strip] {
                        assert_eq!(decode_with_rxing(&image), vec![]);
                    }
                }
            }
        }
    }

    #[test]
    fn reads_codes_in_pictures_smaller_than_a_maxicode() {
        for (format, width, height) in [
            (BarcodeFormat::QR_CODE, 29, 29),
            (BarcodeFormat::DATA_MATRIX, 28, 28),
            (BarcodeFormat::AZTEC, 30, 30),
            (BarcodeFormat::CODE_128, 200, 30),
        ] {
            let code = draw("GRAB", format, width, height);
            let mut image = canvas(code.width() + 4, 32);
            let top = (32 - code.height().min(32)) / 2;
            imageops::overlay(&mut image, &code, 2, i64::from(top));
            let wanted = vec![Code::new(format_name(&format), "GRAB")];
            assert_eq!(decode_with_rxing(&image), wanted, "{format}");
        }
    }

    #[test]
    fn only_http_and_https_values_are_links() {
        assert!(is_link("https://example.com"));
        assert!(is_link("HTTP://EXAMPLE.COM/path"));
        assert!(is_link(" https://example.com/x \n"));
        assert!(!is_link("https://"));
        assert!(!is_link("https://example.com and more"));
        assert!(!is_link("javascript:alert(1)"));
        assert!(!is_link("file:///etc/passwd"));
        assert!(!is_link("mailto:a@example.com"));
        assert!(!is_link("WIFI:S:home;T:WPA;P:secret;;"));
        assert!(!is_link("example.com"));
        assert!(Code::new("QR code", "https://a.example").is_link);
        assert!(!Code::new("QR code", "hello").is_link);
    }

    #[test]
    fn prose_fixture_does_not_false_trigger_a_barcode() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("ocr-two-paragraphs.png");
        let image = image::open(fixture).unwrap().into_rgba8();
        assert_eq!(decode_with_rxing(&image), vec![]);
        assert_eq!(decode(&image), vec![]);
    }

    #[test]
    fn rxing_keeps_real_1d_inverted_and_2d_codes() {
        let code128 = draw("GRAB-IT 0043", BarcodeFormat::CODE_128, 480, 120);
        assert_eq!(
            decode_with_rxing(&code128),
            vec![Code::new("Code 128", "GRAB-IT 0043")]
        );

        let mut inverted_1d = draw("DARK-1D-42", BarcodeFormat::CODE_128, 480, 120);
        imageops::invert(&mut inverted_1d);
        assert_eq!(
            decode_with_rxing(&inverted_1d),
            vec![Code::new("Code 128", "DARK-1D-42")]
        );

        let ean8 = draw("96385074", BarcodeFormat::EAN_8, 320, 120);
        assert_eq!(
            decode_with_rxing(&ean8),
            vec![Code::new("EAN-8", "96385074")]
        );

        let qr = draw("https://example.com/2d", BarcodeFormat::QR_CODE, 240, 240);
        assert_eq!(
            decode_with_rxing(&qr),
            vec![Code::new("QR code", "https://example.com/2d")]
        );

        let dm = draw("dm-payload", BarcodeFormat::DATA_MATRIX, 200, 200);
        assert_eq!(
            decode_with_rxing(&dm),
            vec![Code::new("Data Matrix", "dm-payload")]
        );
    }

    #[test]
    fn rxing_reads_code_39_however_long_large_or_turned() {
        for (value, scale) in [
            ("A1", 3),
            ("GRAB-0043", 1),
            ("GRAB-0043", 5),
            ("LONG SERIAL 12345678", 2),
        ] {
            let draw = |value| {
                let code = draw(value, BarcodeFormat::CODE_39, 1, 40 * scale);
                let size = (code.width() * scale, code.height());
                imageops::resize(&code, size.0, size.1, imageops::FilterType::Nearest)
            };
            let (left, right) = (draw("LEFT"), draw(value));
            let mut page = canvas(left.width() + right.width() + 180, left.height() + 80);
            imageops::overlay(&mut page, &left, 50, 40);
            imageops::overlay(&mut page, &right, 110 + i64::from(left.width()), 40);
            let turned = imageops::rotate180(&page);
            let upright = [Code::new("Code 39", "LEFT"), Code::new("Code 39", value)];
            let mut reversed = upright.clone();
            reversed.reverse();
            assert_eq!(decode_with_rxing(&page), upright, "{value} x{scale}");
            assert_eq!(decode_with_rxing(&imageops::rotate90(&page)), upright);
            assert_eq!(decode_with_rxing(&turned), reversed, "{value} x{scale}");
        }
    }

    #[test]
    fn rxing_reads_every_code_on_a_sheet() {
        let long = "https://example.com/tickets/seat/".repeat(3);
        for (format, start, size, gap) in [
            (BarcodeFormat::QR_CODE, "code ", (120, 120), 40),
            (BarcodeFormat::QR_CODE, long.as_str(), (1, 1), 0),
            (BarcodeFormat::DATA_MATRIX, "code ", (100, 100), 40),
            (BarcodeFormat::CODE_128, "code ", (260, 60), 40),
        ] {
            let codes: Vec<RgbaImage> = (10..34)
                .map(|n| {
                    let code = draw(&format!("{start}{n}"), format, size.0, size.1);
                    if gap > 0 {
                        return code;
                    }
                    let size = (code.width() * 3, code.height() * 3);
                    imageops::resize(&code, size.0, size.1, imageops::FilterType::Nearest)
                })
                .collect();
            let (width, height) = (codes[0].width() + gap, codes[0].height() + gap);
            let mut page = canvas(6 * width + 40, 4 * height + 40);
            for (code, n) in codes.iter().zip(0..) {
                let (x, y) = (20 + n % 6 * width, 20 + n / 6 * height);
                imageops::overlay(&mut page, code, i64::from(x), i64::from(y));
            }
            let wanted: Vec<Code> = (10..34)
                .map(|n| Code::new(format_name(&format), format!("{start}{n}")))
                .collect();
            assert_eq!(decode_with_rxing(&page), wanted, "{format}");
            let mut dark = page;
            imageops::invert(&mut dark);
            assert_eq!(decode_with_rxing(&dark), wanted, "{format} on dark");
        }
    }

    #[test]
    fn rxing_reads_a_gs1_databar() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("code-databar.png");
        assert_eq!(
            decode_with_rxing(&image::open(fixture).unwrap().into_rgba8()),
            [Code::new("GS1 DataBar", "20012345678909")]
        );
    }

    #[test]
    fn single_scanline_1d_impostor_is_rejected() {
        let full = draw("FAKE-ROW-1", BarcodeFormat::CODE_128, 480, 120);
        let sliver = imageops::crop_imm(&full, 0, 58, full.width(), 3).to_image();
        let mut page = canvas(full.width(), 120);
        imageops::overlay(&mut page, &sliver, 0, 58);
        assert_eq!(decode_with_rxing(&page), vec![]);
    }

    #[test]
    fn vision_symbologies_map_to_human_format_names() {
        assert_eq!(vision_format_name("VNBarcodeSymbologyQR"), "QR code");
        assert_eq!(
            vision_format_name("VNBarcodeSymbologyMicroQR"),
            "Micro QR code"
        );
        assert_eq!(vision_format_name("VNBarcodeSymbologyAztec"), "Aztec");
        assert_eq!(
            vision_format_name("VNBarcodeSymbologyDataMatrix"),
            "Data Matrix"
        );
        assert_eq!(vision_format_name("VNBarcodeSymbologyPDF417"), "PDF417");
        assert_eq!(vision_format_name("VNBarcodeSymbologyCode128"), "Code 128");
        assert_eq!(vision_format_name("VNBarcodeSymbologyCode39"), "Code 39");
        assert_eq!(vision_format_name("VNBarcodeSymbologyCode93"), "Code 93");
        assert_eq!(vision_format_name("VNBarcodeSymbologyEAN8"), "EAN-8");
        assert_eq!(vision_format_name("VNBarcodeSymbologyEAN13"), "EAN-13");
        assert_eq!(vision_format_name("VNBarcodeSymbologyUPCE"), "UPC-E");
        assert_eq!(vision_format_name("VNBarcodeSymbologyI2of5"), "ITF");
        assert_eq!(vision_format_name("VNBarcodeSymbologyITF14"), "ITF");
        assert_eq!(vision_format_name("VNBarcodeSymbologyCodabar"), "Codabar");
        assert_eq!(
            vision_format_name("VNBarcodeSymbologyGS1DataBar"),
            "GS1 DataBar"
        );
        assert_eq!(
            vision_format_name("VNBarcodeSymbologyGS1DataBarExpanded"),
            "GS1 DataBar Expanded"
        );
        assert_eq!(vision_format_name("VNBarcodeSymbologyUnknown"), "Barcode");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_decodes_codes_in_reading_order_and_ignores_prose() {
        let mut image = canvas(1100, 420);
        let qr = draw("first", BarcodeFormat::QR_CODE, 260, 260);
        let bar = draw("second", BarcodeFormat::CODE_128, 440, 140);
        imageops::overlay(&mut image, &qr, 40, 60);
        imageops::overlay(&mut image, &bar, 600, 120);
        let Some(vision_result) = mac::decode(&image) else {
            return;
        };
        let codes = vision_result.expect("Vision barcode detection should succeed");
        let found: Vec<_> = codes
            .iter()
            .map(|code| (code.format.as_str(), code.value.as_str()))
            .collect();
        assert_eq!(found, [("QR code", "first"), ("Code 128", "second")]);

        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("ocr-two-paragraphs.png");
        let prose = image::open(fixture).unwrap().into_rgba8();
        assert_eq!(mac::decode(&prose).unwrap().unwrap(), vec![]);
    }
}
