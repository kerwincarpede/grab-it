use std::{collections::HashMap, io::Write, time::Duration};

use color_quant::NeuQuant;
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use image::RgbaImage;

const MAX_COLOURS: usize = 255;
const MAX_EXACT_COLOURS: usize = 160;
const EXACT_SHARE: usize = 1000;
const SAMPLE_EVERY: i32 = 10;
const SAMPLE_ALL_BELOW: usize = 20_000;
const GOOD_ERROR: f64 = 8.0;
const FAR_OFF: u32 = 400;
const FEW_FAR_OFF: f64 = 0.002;
const SHORTEST_DELAY: u64 = 2;
const VIDEO_NOISE: u32 = 48;
const FINE_NOISE: u32 = 12;
const MOVING_PART: usize = 4;
const SETTLED_PART: usize = 100;

type Rgb = [u8; 3];

fn packed([r, g, b]: Rgb) -> u32 {
    u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

fn distance(a: Rgb, b: Rgb) -> u32 {
    (0..3)
        .map(|channel| u32::from(a[channel].abs_diff(b[channel])).pow(2))
        .sum()
}

fn colours_by_count(pixels: &[Rgb]) -> Vec<(Rgb, usize)> {
    let mut counts: HashMap<Rgb, usize> = HashMap::new();
    for run in pixels.chunk_by(|a, b| a == b) {
        *counts.entry(run[0]).or_default() += run.len();
    }
    let mut counts: Vec<(Rgb, usize)> = counts.into_iter().collect();
    counts.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    counts
}

fn choose_colours(pixels: &[Rgb]) -> Vec<Rgb> {
    let counts = colours_by_count(pixels);
    if counts.len() <= MAX_COLOURS {
        return counts.into_iter().map(|(colour, _)| colour).collect();
    }
    let mut colours: Vec<Rgb> = counts
        .iter()
        .take(MAX_EXACT_COLOURS)
        .take_while(|(_, count)| count * EXACT_SHARE >= pixels.len())
        .map(|(colour, _)| *colour)
        .collect();
    let exact: HashMap<Rgb, ()> = colours.iter().map(|colour| (*colour, ())).collect();
    let rest: Vec<u8> = pixels
        .iter()
        .filter(|colour| !exact.contains_key(*colour))
        .flat_map(|[r, g, b]| [*r, *g, *b, 255])
        .collect();
    let every = if rest.len() / 4 < SAMPLE_ALL_BELOW {
        1
    } else {
        SAMPLE_EVERY
    };
    let quantised = NeuQuant::new(every, MAX_COLOURS - colours.len(), &rest).color_map_rgb();
    colours.extend_from_slice(quantised.as_chunks::<3>().0);
    colours
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Fit {
    error: f64,
    far_off: f64,
}

impl Fit {
    fn is_close_to(self, best: Fit) -> bool {
        self.error <= (best.error * 1.5).max(GOOD_ERROR)
            && self.far_off <= (best.far_off * 2.0).max(FEW_FAR_OFF)
    }
}

struct Palette {
    colours: Vec<Rgb>,
    channels: [Vec<i32>; 3],
    exact: HashMap<Rgb, u8>,
    nearby: Vec<u16>,
    best: Fit,
}

impl Palette {
    fn new(pixels: &[Rgb]) -> Self {
        let colours = choose_colours(pixels);
        let mut exact = HashMap::new();
        for (index, colour) in colours.iter().enumerate() {
            exact.entry(*colour).or_insert(index as u8);
        }
        let mut palette = Self {
            channels: [0, 1, 2]
                .map(|channel| colours.iter().map(|c| i32::from(c[channel])).collect()),
            colours,
            exact,
            nearby: vec![u16::MAX; 1 << 18],
            best: Fit::default(),
        };
        palette.best = palette.map(pixels).1;
        palette
    }

    fn transparent(&self) -> u8 {
        self.colours.len() as u8
    }

    fn table(&self) -> Vec<u8> {
        let mut table = self.colours.as_flattened().to_vec();
        table.extend([0, 0, 0]);
        table
    }

    fn nearest(&self, colour: Rgb) -> u8 {
        let [r, g, b] = colour.map(i32::from);
        let [reds, greens, blues] = &self.channels;
        let mut distances = [i32::MAX; MAX_COLOURS];
        for (((out, red), green), blue) in distances.iter_mut().zip(reds).zip(greens).zip(blues) {
            let (dr, dg, db) = (red - r, green - g, blue - b);
            *out = dr * dr + dg * dg + db * db;
        }
        let least = distances.iter().copied().min().unwrap_or(0);
        distances
            .iter()
            .position(|&distance| distance == least)
            .unwrap_or(0) as u8
    }

    fn index_of(&mut self, colour: Rgb) -> u8 {
        if let Some(&index) = self.exact.get(&colour) {
            return index;
        }
        let [r, g, b] = colour.map(|value| usize::from(value >> 2));
        let near = r << 12 | g << 6 | b;
        if self.nearby[near] == u16::MAX {
            let middle = colour.map(|value| value & !3 | 2);
            self.nearby[near] = u16::from(self.nearest(middle));
        }
        self.nearby[near] as u8
    }

    fn map(&mut self, pixels: &[Rgb]) -> (Vec<u8>, Fit) {
        let mut indexes = Vec::with_capacity(pixels.len());
        let mut error = 0u64;
        let mut far_off = 0usize;
        for run in pixels.chunk_by(|a, b| a == b) {
            let index = self.index_of(run[0]);
            let off = distance(run[0], self.colours[usize::from(index)]);
            error += u64::from(off) * run.len() as u64;
            if off > FAR_OFF {
                far_off += run.len();
            }
            indexes.resize(indexes.len() + run.len(), index);
        }
        let count = pixels.len().max(1) as f64;
        let fit = Fit {
            error: error as f64 / count,
            far_off: far_off as f64 / count,
        };
        (indexes, fit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bounds {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Bounds {
    fn around(places: impl Iterator<Item = usize>, width: usize) -> Option<Self> {
        places
            .map(|at| (at % width, at / width))
            .fold(None, |bounds, (x, y)| {
                let bounds = bounds.unwrap_or(Self {
                    left: x,
                    top: y,
                    right: x + 1,
                    bottom: y + 1,
                });
                Some(Self {
                    left: bounds.left.min(x),
                    top: bounds.top.min(y),
                    right: bounds.right.max(x + 1),
                    bottom: bounds.bottom.max(y + 1),
                })
            })
    }
}

fn changed_pixels(before: &[u8], after: &[u8], width: usize, noise: u32) -> Vec<usize> {
    let mut changed = Vec::new();
    let rows = before
        .chunks_exact(width * 4)
        .zip(after.chunks_exact(width * 4));
    for (y, (old, new)) in rows.enumerate() {
        if old == new {
            continue;
        }
        let pixels = old.as_chunks::<4>().0.iter().zip(new.as_chunks::<4>().0);
        changed.extend(
            pixels
                .enumerate()
                .filter(|(_, ([a, b, c, _], [d, e, f, _]))| {
                    distance([*a, *b, *c], [*d, *e, *f]) > noise
                })
                .map(|(x, _)| y * width + x),
        );
    }
    changed
}

#[derive(Default)]
struct Clock {
    shown: Duration,
    written: u64,
}

impl Clock {
    fn delay_for(&mut self, shown: Duration) -> u16 {
        self.shown += shown;
        let wanted = ((self.shown.as_millis() as u64 + 5) / 10).saturating_sub(self.written);
        let delay = wanted.clamp(SHORTEST_DELAY, u64::from(u16::MAX));
        self.written += delay;
        delay as u16
    }
}

struct Canvas<W: Write> {
    encoder: Encoder<W>,
    source: RgbaImage,
    shown: Vec<Rgb>,
    shared: Palette,
    own: Option<Palette>,
    noise: u32,
    unsettled: bool,
}

pub struct GifWriter<W: Write> {
    out: Option<W>,
    canvas: Option<Canvas<W>>,
    clock: Clock,
    noise: u32,
}

fn write_error(err: impl std::fmt::Display) -> String {
    format!("could not write a frame: {err}")
}

fn colour_at(pixels: &[u8], at: usize) -> Rgb {
    [pixels[at * 4], pixels[at * 4 + 1], pixels[at * 4 + 2]]
}

impl<W: Write> GifWriter<W> {
    pub fn new(out: W) -> Self {
        Self {
            out: Some(out),
            canvas: None,
            clock: Clock::default(),
            noise: 0,
        }
    }

    pub fn for_video(out: W) -> Self {
        Self {
            noise: VIDEO_NOISE,
            ..Self::new(out)
        }
    }

    pub fn write(&mut self, image: RgbaImage, shown: Duration) -> Result<Duration, String> {
        let delay = self.clock.delay_for(shown);
        match &mut self.canvas {
            Some(canvas) => canvas.change_to(image, delay)?,
            None => {
                let out = self.out.take().ok_or("the recording is already finished")?;
                self.canvas = Some(Canvas::start(out, image, delay, self.noise)?);
            }
        }
        Ok(Duration::from_millis(u64::from(delay) * 10))
    }

    pub fn finish(self) -> Result<(), String> {
        match self.canvas {
            Some(canvas) => canvas
                .encoder
                .into_inner()
                .map_err(write_error)?
                .flush()
                .map_err(write_error),
            None => Ok(()),
        }
    }
}

impl<W: Write> Canvas<W> {
    fn start(out: W, image: RgbaImage, delay: u16, noise: u32) -> Result<Self, String> {
        let side = |value: u32| {
            u16::try_from(value).map_err(|_| "the recorded area is too large for a GIF".to_owned())
        };
        let (width, height) = (side(image.width())?, side(image.height())?);
        let pixels: Vec<Rgb> = image
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        let mut shared = Palette::new(&pixels);
        let (indexes, _) = shared.map(&pixels);
        let mut encoder = Encoder::new(out, width, height, &shared.table()).map_err(write_error)?;
        encoder.set_repeat(Repeat::Infinite).map_err(write_error)?;
        let shown = indexes
            .iter()
            .map(|&index| shared.colours[usize::from(index)])
            .collect();
        encoder
            .write_frame(&Frame {
                delay,
                dispose: DisposalMethod::Keep,
                width,
                height,
                buffer: indexes.into(),
                ..Frame::default()
            })
            .map_err(write_error)?;
        Ok(Self {
            encoder,
            source: image,
            shown,
            shared,
            own: None,
            noise,
            unsettled: false,
        })
    }

    fn changed_in(&mut self, image: &RgbaImage, width: usize) -> Vec<usize> {
        let changed = changed_pixels(self.source.as_raw(), image.as_raw(), width, self.noise);
        if self.noise <= FINE_NOISE {
            return changed;
        }
        let pixels = self.shown.len();
        if changed.len() > pixels / MOVING_PART {
            self.unsettled = true;
            return (0..pixels).collect();
        }
        if !self.unsettled {
            return changed;
        }
        let finer = changed_pixels(self.source.as_raw(), image.as_raw(), width, FINE_NOISE);
        self.unsettled = finer.len() > pixels / SETTLED_PART;
        if self.unsettled {
            finer
        } else {
            (0..pixels).collect()
        }
    }

    fn change_to(&mut self, image: RgbaImage, delay: u16) -> Result<(), String> {
        if image.dimensions() != self.source.dimensions() {
            return Err("the recorded area changed size".to_owned());
        }
        let width = image.width() as usize;
        let changed = self.changed_in(&image, width);
        let colours: Vec<Rgb> = changed
            .iter()
            .map(|&at| colour_at(image.as_raw(), at))
            .collect();
        let source: &mut [u8] = &mut self.source;
        for (&at, colour) in changed.iter().zip(&colours) {
            source[at * 4..at * 4 + 3].copy_from_slice(colour);
        }

        let (mut indexes, fit) = self.shared.map(&colours);
        let mut uses_shared = fit.is_close_to(self.shared.best);
        if !uses_shared {
            let again = self
                .own
                .as_mut()
                .map(|own| (own.map(&colours), own.best))
                .filter(|((_, fit), best)| fit.is_close_to(*best));
            indexes = match again {
                Some(((indexes, _), _)) => indexes,
                None => {
                    let mut own = Palette::new(&colours);
                    let (indexes, _) = own.map(&colours);
                    self.own = Some(own);
                    indexes
                }
            };
        }
        if colours.is_empty() {
            uses_shared = true;
        }
        let palette = match &self.own {
            Some(own) if !uses_shared => own,
            _ => &self.shared,
        };

        let mut drawn = Vec::with_capacity(changed.len());
        for (&at, &index) in changed.iter().zip(&indexes) {
            let colour = palette.colours[usize::from(index)];
            if packed(self.shown[at]) != packed(colour) {
                self.shown[at] = colour;
                drawn.push((at, index));
            }
        }
        let bounds = Bounds::around(drawn.iter().map(|(at, _)| *at), width).unwrap_or(Bounds {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        });
        let across = bounds.right - bounds.left;
        let down = bounds.bottom - bounds.top;
        let mut buffer = vec![palette.transparent(); across * down];
        for (at, index) in drawn {
            let (x, y) = (at % width - bounds.left, at / width - bounds.top);
            buffer[y * across + x] = index;
        }
        self.encoder
            .write_frame(&Frame {
                delay,
                dispose: DisposalMethod::Keep,
                transparent: Some(palette.transparent()),
                left: bounds.left as u16,
                top: bounds.top as u16,
                width: across as u16,
                height: down as u16,
                palette: (!uses_shared).then(|| palette.table()),
                buffer: buffer.into(),
                ..Frame::default()
            })
            .map_err(write_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{AnimationDecoder, Rgba, codecs::gif::GifDecoder};

    fn written(frames: Vec<(RgbaImage, u64)>) -> (Vec<u8>, Vec<Duration>) {
        let mut out = Vec::new();
        let mut writer = GifWriter::new(&mut out);
        let delays = frames
            .into_iter()
            .map(|(image, ms)| writer.write(image, Duration::from_millis(ms)).unwrap())
            .collect();
        writer.finish().unwrap();
        (out, delays)
    }

    fn played(bytes: &[u8]) -> Vec<(RgbaImage, Duration)> {
        GifDecoder::new(std::io::Cursor::new(bytes))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap()
            .into_iter()
            .map(|frame| (frame.buffer().clone(), Duration::from(frame.delay())))
            .collect()
    }

    fn stored(bytes: &[u8]) -> Vec<Frame<'static>> {
        let mut decoder = gif::DecodeOptions::new().read_info(bytes).unwrap();
        let mut frames = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            frames.push(frame.clone());
        }
        frames
    }

    fn gradient(width: u32, height: u32, shift: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            Rgba([
                ((x * 255) / width) as u8,
                ((y * 255) / height) as u8,
                (((x + y) * 3 + shift) % 256) as u8,
                255,
            ])
        })
    }

    fn mean_error(a: &RgbaImage, b: &RgbaImage) -> f64 {
        let total: u64 = a
            .pixels()
            .zip(b.pixels())
            .map(|(a, b)| u64::from(distance([a[0], a[1], a[2]], [b[0], b[1], b[2]])))
            .sum();
        total as f64 / f64::from(a.width() * a.height())
    }

    #[test]
    fn the_first_frame_is_whole_and_later_ones_hold_only_what_changed() {
        let first = RgbaImage::from_pixel(40, 30, Rgba([20, 30, 40, 255]));
        let mut second = first.clone();
        for (x, y) in [(5, 7), (9, 12)] {
            second.put_pixel(x, y, Rgba([250, 10, 10, 255]));
        }
        let (bytes, _) = written(vec![(first.clone(), 100), (second.clone(), 100)]);

        let frames = stored(&bytes);
        assert_eq!((frames[0].width, frames[0].height), (40, 30));
        assert_eq!(frames[0].transparent, None);
        assert_eq!(
            (
                frames[1].left,
                frames[1].top,
                frames[1].width,
                frames[1].height
            ),
            (5, 7, 5, 6)
        );
        assert_eq!(frames[1].dispose, DisposalMethod::Keep);

        let played = played(&bytes);
        assert_eq!(played[0].0, first);
        assert_eq!(played[1].0, second);
    }

    #[test]
    fn a_colour_the_palette_lacks_gets_a_palette_of_its_own() {
        let first = RgbaImage::from_pixel(64, 64, Rgba([240, 240, 240, 255]));
        let second = gradient(64, 64, 0);
        let (bytes, _) = written(vec![
            (first.clone(), 100),
            (second.clone(), 100),
            (first.clone(), 100),
        ]);
        let frames = stored(&bytes);
        assert!(frames[0].palette.is_none());
        assert!(frames[1].palette.is_some());
        assert!(frames[2].palette.is_none());
        let played = played(&bytes);
        let error = mean_error(&played[1].0, &second);
        assert!(error < 300.0, "{error}");
        assert_eq!(played[2].0, first);
    }

    #[test]
    fn a_still_part_never_shimmers_while_another_part_moves() {
        let frames: Vec<RgbaImage> = (0..5)
            .map(|step| {
                let mut image = gradient(80, 60, 0);
                for y in 0..60 {
                    for x in 40..80 {
                        image.put_pixel(x, y, *gradient(80, 60, step * 40).get_pixel(x, y));
                    }
                }
                image
            })
            .collect();
        let (bytes, _) = written(frames.into_iter().map(|frame| (frame, 100)).collect());
        let played = played(&bytes);
        let still = |image: &RgbaImage| image::imageops::crop_imm(image, 0, 0, 40, 60).to_image();
        for (frame, _) in &played[1..] {
            assert_eq!(still(frame), still(&played[0].0));
        }
    }

    #[test]
    fn popular_colours_are_kept_exactly_beside_a_photo() {
        let mut image = gradient(200, 200, 0);
        for y in 0..200 {
            for x in 0..60 {
                image.put_pixel(x, y, Rgba([31, 33, 37, 255]));
            }
        }
        let (bytes, _) = written(vec![(image, 100)]);
        assert_eq!(
            played(&bytes)[0].0.get_pixel(10, 10),
            &Rgba([31, 33, 37, 255])
        );
    }

    #[test]
    fn an_unchanged_frame_is_one_transparent_pixel() {
        let image = gradient(50, 40, 0);
        let (bytes, _) = written(vec![(image.clone(), 100), (image, 60_000)]);
        let frames = stored(&bytes);
        assert_eq!((frames[1].width, frames[1].height), (1, 1));
        assert_eq!(frames[1].delay, 6000);
        let played = played(&bytes);
        assert_eq!(played[0].0, played[1].0);
    }

    #[test]
    fn a_video_s_noise_is_not_redrawn_but_a_slow_change_is() {
        let grey = |level: u8| RgbaImage::from_pixel(8, 8, Rgba([level, level, level, 255]));
        let levels = [100, 102, 100, 103, 104, 106, 108];
        let mut out = Vec::new();
        let mut writer = GifWriter::for_video(&mut out);
        for level in levels {
            writer
                .write(grey(level), Duration::from_millis(100))
                .unwrap();
        }
        writer.finish().unwrap();
        let shown: Vec<u8> = played(&out)
            .iter()
            .map(|(frame, _)| frame.get_pixel(3, 3)[0])
            .collect();
        assert_eq!(shown[..5], [100; 5]);
        assert!(shown[6].abs_diff(108) <= 4, "{shown:?}");
        let frames = stored(&out);
        assert!(
            frames[1..5]
                .iter()
                .all(|frame| (frame.width, frame.height) == (1, 1))
        );
    }

    #[test]
    fn a_big_change_leaves_nothing_of_the_picture_before_it() {
        let halves = |left: u8, right: u8| {
            RgbaImage::from_fn(40, 40, |x, _| {
                let level = if x < 20 { left } else { right };
                Rgba([level, level, level, 255])
            })
        };
        let mut out = Vec::new();
        let mut writer = GifWriter::for_video(&mut out);
        for (left, right) in [(100, 100), (200, 103), (200, 105), (200, 107)] {
            writer
                .write(halves(left, right), Duration::from_millis(100))
                .unwrap();
        }
        writer.finish().unwrap();
        let shown: Vec<u8> = played(&out)
            .iter()
            .map(|(frame, _)| frame.get_pixel(30, 5)[0])
            .collect();
        assert_eq!(shown, [100, 103, 105, 105]);
    }

    #[test]
    fn rounding_a_delay_never_adds_up() {
        let mut clock = Clock::default();
        let delays: Vec<u16> = (0..6)
            .map(|_| clock.delay_for(Duration::from_millis(104)))
            .collect();
        assert_eq!(delays, [10, 11, 10, 11, 10, 10]);
        assert_eq!(clock.written, 62);
        assert_eq!(clock.delay_for(Duration::from_millis(1)), 2);
        assert_eq!(clock.delay_for(Duration::from_secs(4000)), u16::MAX);
    }

    #[test]
    fn a_frame_of_another_size_is_refused() {
        let mut writer = GifWriter::new(Vec::new());
        writer
            .write(gradient(8, 8, 0), Duration::from_millis(100))
            .unwrap();
        assert!(
            writer
                .write(gradient(9, 8, 0), Duration::from_millis(100))
                .is_err()
        );
        assert!(GifWriter::new(Vec::<u8>::new()).finish().is_ok());
    }
}
