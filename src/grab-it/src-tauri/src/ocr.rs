use std::{
    fmt, fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use rten::Model;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};

use image::RgbaImage;

use crate::rt::AppHandle;
use crate::{
    away::{Away, is_away},
    capture::Rect,
    clear_background::{on_paper, papers},
    codes::{self, Code},
    library::{LIBRARY_CHANGED_EVENT, LibraryResult, LibraryState, OcrJob},
    ocr_tiles::{merge_tiles, tile_lines, tiles},
    ocr_vision::reading_order,
    unspaced::runs_on,
};

const MAX_INDENT_CHARS: f64 = 8.0;
const MIN_OCRS_TILE: u32 = 1200;
const WORD_MARGIN: f32 = 0.2;

pub const MODELS_DIR: &str = "ocr-models";
pub const MODELS_DIR_ENV: &str = "GRAB_IT_OCR_MODELS";
pub const OCR_STATUS_EVENT: &str = "ocr-status";

pub const MODELS: [&str; 2] = ["text-detection.onnx", "text-recognition.onnx"];

#[derive(Debug)]
pub enum OcrError {
    Model(String),
    Image(image::ImageError),
    Engine(String),
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(err) => write!(f, "could not load the text recognition models: {err}"),
            Self::Image(err) => write!(f, "could not read the capture: {err}"),
            Self::Engine(err) => write!(f, "text recognition failed: {err}"),
        }
    }
}

impl std::error::Error for OcrError {}

impl From<image::ImageError> for OcrError {
    fn from(err: image::ImageError) -> Self {
        Self::Image(err)
    }
}

fn engine_error(err: impl fmt::Display) -> OcrError {
    OcrError::Engine(err.to_string())
}

pub type OcrResult<T> = std::result::Result<T, OcrError>;

pub fn models_dir(resources: &Path) -> PathBuf {
    match std::env::var_os(MODELS_DIR_ENV) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => resources.join(MODELS_DIR),
    }
}

pub fn remove_downloaded_models(app_data: &Path) {
    let dir = app_data.join(MODELS_DIR);
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let ours = MODELS.iter().any(|model| {
            name == *model
                || name
                    .strip_prefix(model)
                    .is_some_and(|rest| rest.starts_with(".part"))
        });
        if ours && let Err(err) = fs::remove_file(entry.path()) {
            eprintln!(
                "Grab-it: could not delete {}: {err}",
                entry.path().display()
            );
        }
    }
    let _ = fs::remove_dir(&dir);
}

pub struct Ocr {
    engine: OcrEngine,
}

impl Ocr {
    pub fn load(dir: &Path) -> OcrResult<Self> {
        let load = |model: &str| {
            Model::load_file(dir.join(model))
                .map_err(|err| OcrError::Model(format!("{model}: {err}")))
        };
        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(load(MODELS[0])?),
            recognition_model: Some(load(MODELS[1])?),
            ..Default::default()
        })
        .map_err(engine_error)?;
        Ok(Self { engine })
    }

    pub fn read_capture(&self, png: &Path) -> OcrResult<(Vec<OcrLine>, RgbaImage)> {
        let image = crate::picture::open(png)?.into_rgba8();
        let lines = self.read_picture(&image)?;
        Ok((lines, image))
    }

    pub fn read_picture(&self, image: &RgbaImage) -> OcrResult<Vec<OcrLine>> {
        let papers = papers(image);
        let Some((first, others)) = papers.split_first() else {
            return self.read_image(&image::DynamicImage::ImageRgba8(image.clone()).into_rgb8());
        };
        let mut lines = self.read_image(&on_paper(image, *first))?;
        for paper in others {
            let known = lines.len();
            for line in self.read_image(&on_paper(image, *paper))? {
                if !lines[..known]
                    .iter()
                    .any(|seen| covers(&seen.rect, &line.rect))
                {
                    lines.push(line);
                }
            }
            lines = reading_order(lines);
        }
        Ok(lines)
    }

    pub fn read_image(&self, image: &image::RgbImage) -> OcrResult<Vec<OcrLine>> {
        let system = crate::ocr_vision::read(image)
            .map(|read| ("Vision", read))
            .or_else(|| crate::ocr_windows::read(image).map(|read| ("Windows OCR", read)));
        match system {
            Some((_, Ok(lines))) => return Ok(lines),
            Some((engine, Err(err))) => {
                eprintln!("Grab-it: {engine} could not read the text, reading it with ocrs: {err}");
            }
            None => {}
        }
        self.read_with_ocrs(image)
    }

    fn read_with_ocrs(&self, image: &image::RgbImage) -> OcrResult<Vec<OcrLine>> {
        let (width, height) = image.dimensions();
        let max_height = (width / 4 * 3).max(MIN_OCRS_TILE);
        let tiles = tiles((width, height), (width, max_height));
        if let [_] = tiles.as_slice() {
            return self.read_tile(image);
        }
        let mut lines = Vec::new();
        for tile in &tiles {
            lines.extend(tile_lines(self.read_tile(&tile.crop(image))?, tile));
        }
        Ok(reading_order(merge_tiles(lines)))
    }

    fn read_tile(&self, image: &image::RgbImage) -> OcrResult<Vec<OcrLine>> {
        let size = image.dimensions();
        let source = ImageSource::from_bytes(image.as_raw(), size).map_err(engine_error)?;
        let input = self.engine.prepare_input(source).map_err(engine_error)?;
        let words = self.engine.detect_words(&input).map_err(engine_error)?;
        let lines: Vec<Vec<_>> = self
            .engine
            .find_text_lines(&input, &words)
            .into_iter()
            .map(|line| {
                line.into_iter()
                    .map(|word| {
                        let margin = word.width().min(word.height()) * WORD_MARGIN;
                        word.expanded(margin, margin)
                    })
                    .collect()
            })
            .collect();
        let lines = self
            .engine
            .recognize_text(&input, &lines)
            .map_err(engine_error)?
            .into_iter()
            .flatten()
            .filter_map(|line| {
                let text = line.to_string().trim().to_owned();
                (text.chars().count() > 1).then(|| OcrLine {
                    text,
                    rect: clamped(&line, size),
                    words: line
                        .words()
                        .map(|word| OcrWord {
                            text: word.to_string(),
                            rect: clamped(&word, size),
                        })
                        .collect(),
                })
            })
            .collect();
        Ok(lines)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OcrLine {
    pub text: String,
    #[serde(flatten)]
    pub rect: Rect,
    pub words: Vec<OcrWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OcrWord {
    pub text: String,
    #[serde(flatten)]
    pub rect: Rect,
}

fn covers(seen: &Rect, line: &Rect) -> bool {
    let shared = |a: i32, a_length: u32, b: i32, b_length: u32| {
        let end = (i64::from(a) + i64::from(a_length)).min(i64::from(b) + i64::from(b_length));
        (end - i64::from(a.max(b))).max(0)
    };
    let both = shared(seen.x, seen.width, line.x, line.width)
        * shared(seen.y, seen.height, line.y, line.height);
    2 * both >= i64::from(line.width) * i64::from(line.height)
}

fn clamped(item: &impl TextItem, (width, height): (u32, u32)) -> Rect {
    let rect = item.bounding_rect();
    let clamp_x = |x: i32| x.clamp(0, i32::try_from(width).unwrap_or(i32::MAX));
    let clamp_y = |y: i32| y.clamp(0, i32::try_from(height).unwrap_or(i32::MAX));
    let (left, right) = (clamp_x(rect.left()), clamp_x(rect.right()));
    let (top, bottom) = (clamp_y(rect.top()), clamp_y(rect.bottom()));
    Rect {
        x: left,
        y: top,
        width: right.saturating_sub(left).max(0).unsigned_abs(),
        height: bottom.saturating_sub(top).max(0).unsigned_abs(),
    }
}

struct MergedLine {
    text: String,
    rect: Rect,
    boxed: bool,
    on_multi_item_row: bool,
}

pub fn lines_text(lines: &[OcrLine]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let is_boxed = |line: &OcrLine| line.rect.width > 0 && line.rect.height > 0;
    if !lines.iter().any(is_boxed) {
        return lines
            .iter()
            .map(|line| normalise_ellipses(&line.text))
            .collect::<Vec<_>>()
            .join("\n");
    }

    let mut merged: Vec<MergedLine> = Vec::with_capacity(lines.len());
    for line in lines {
        let text = normalise_ellipses(&line.text);
        let boxed = is_boxed(line);
        if boxed
            && let Some(prev) = merged.last_mut()
            && prev.boxed
            && should_merge_fragments(&prev.rect, &line.rect)
        {
            if !prev.text.is_empty()
                && !text.is_empty()
                && !prev.text.ends_with(char::is_whitespace)
                && !text.starts_with(char::is_whitespace)
                && !runs_on(&prev.text, &text)
            {
                prev.text.push(' ');
            }
            prev.text.push_str(&text);
            prev.rect = union_rect(prev.rect, line.rect);
            continue;
        }
        merged.push(MergedLine {
            text,
            rect: line.rect,
            boxed,
            on_multi_item_row: false,
        });
    }

    let mut blocks: Vec<Vec<MergedLine>> = Vec::new();
    let mut current: Vec<MergedLine> = Vec::new();
    for mut line in merged {
        let mut start_new_block = false;
        if let Some(prev) = current.last_mut()
            && prev.boxed
            && line.boxed
        {
            if same_baseline(&prev.rect, &line.rect) {
                prev.on_multi_item_row = true;
                line.on_multi_item_row = true;
            } else {
                let ref_h = i64::from(prev.rect.height.max(line.rect.height));
                let prev_cy2 = 2 * i64::from(prev.rect.y) + i64::from(prev.rect.height);
                let line_cy2 = 2 * i64::from(line.rect.y) + i64::from(line.rect.height);
                let column_reset = line_cy2 < prev_cy2;
                let prev_bottom = i64::from(prev.rect.y) + i64::from(prev.rect.height);
                let gap = i64::from(line.rect.y) - prev_bottom;
                let paragraph_gap = 2 * gap > 3 * ref_h;
                start_new_block = column_reset || paragraph_gap;
            }
        }
        if start_new_block && !current.is_empty() {
            blocks.push(current);
            current = Vec::new();
        }
        current.push(line);
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    let mut formatted_blocks: Vec<String> = Vec::with_capacity(blocks.len());
    for block in blocks {
        let indent_candidates: Vec<&MergedLine> = block
            .iter()
            .filter(|l| l.boxed && !l.on_multi_item_row)
            .collect();
        let (base_x, char_w) = if indent_candidates.len() >= 2 && is_indented(&indent_candidates) {
            let min_x = indent_candidates
                .iter()
                .map(|l| l.rect.x)
                .min()
                .unwrap_or(0);
            let cw = estimate_char_width(&indent_candidates);
            (min_x, cw)
        } else {
            (0, None)
        };

        let mut out_lines: Vec<String> = Vec::with_capacity(block.len());
        for line in block {
            if line.boxed
                && !line.on_multi_item_row
                && let Some(cw) = char_w
            {
                let delta = (line.rect.x - base_x).max(0) as f32;
                let spaces = if delta >= cw * 0.75 {
                    (delta / cw).round().min(64.0) as usize
                } else {
                    0
                };
                if spaces > 0 {
                    let mut indented = String::with_capacity(spaces + line.text.len());
                    for _ in 0..spaces {
                        indented.push(' ');
                    }
                    indented.push_str(&line.text);
                    out_lines.push(indented);
                    continue;
                }
            }
            out_lines.push(line.text);
        }
        formatted_blocks.push(out_lines.join("\n"));
    }

    formatted_blocks.join("\n\n")
}

fn same_baseline(a: &Rect, b: &Rect) -> bool {
    let a_bottom = i64::from(a.y) + i64::from(a.height);
    let b_bottom = i64::from(b.y) + i64::from(b.height);
    let overlap = (a_bottom.min(b_bottom) - i64::from(a.y.max(b.y))).max(0);
    let min_h = i64::from(a.height.min(b.height));
    min_h > 0 && overlap * 2 >= min_h
}

fn should_merge_fragments(prev: &Rect, next: &Rect) -> bool {
    if !same_baseline(prev, next) {
        return false;
    }
    let prev_right = i64::from(prev.x) + i64::from(prev.width);
    let next_right = i64::from(next.x) + i64::from(next.width);
    if next.x < prev.x || next_right <= prev_right {
        return false;
    }
    let avg_h = (f64::from(prev.height) + f64::from(next.height)) * 0.5;
    let gap = (i64::from(next.x) - prev_right) as f64;
    gap >= -(avg_h * 0.5) && gap <= avg_h * 1.1
}

pub fn union_rect(a: Rect, b: Rect) -> Rect {
    let left = a.x.min(b.x);
    let top = a.y.min(b.y);
    let right = (i64::from(a.x) + i64::from(a.width)).max(i64::from(b.x) + i64::from(b.width));
    let bottom = (i64::from(a.y) + i64::from(a.height)).max(i64::from(b.y) + i64::from(b.height));
    Rect {
        x: left,
        y: top,
        width: (right - i64::from(left)).max(0) as u32,
        height: (bottom - i64::from(top)).max(0) as u32,
    }
}

fn is_indented(lines: &[&MergedLine]) -> bool {
    let count = |matches: fn(&str) -> bool| {
        lines
            .iter()
            .filter(|line| matches(line.text.trim()))
            .count()
    };
    3 * count(is_code_line) >= lines.len()
        || (!is_aligned(lines)
            && (2 * count(is_outline_line) >= lines.len() || has_indent_columns(lines)))
}

fn is_code_line(text: &str) -> bool {
    const ANYWHERE: [&str; 14] = [
        " = ", " == ", " != ", " += ", " -= ", " := ", " => ", "->", "::", " && ", " || ", "</",
        "/>", "\":",
    ];
    const BLOCKS: [&str; 16] = [
        "def ", "class ", "if ", "elif ", "else", "for ", "while ", "with ", "try", "except",
        "finally", "match ", "case ", "async ", "switch ", "default",
    ];
    text.ends_with(['{', '}', ';', '[', '('])
        || text.starts_with(['{', '}', ']', ')'])
        || text.starts_with("//")
        || text.starts_with("/*")
        || (text.starts_with('<') && text.ends_with('>'))
        || ANYWHERE.iter().any(|token| text.contains(token))
        || (text.ends_with(':') && BLOCKS.iter().any(|word| text.starts_with(word)))
        || has_call(text)
}

fn has_call(text: &str) -> bool {
    text.match_indices('(').any(|(at, _)| {
        text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && !text[at..].starts_with("(s)")
            && !text[at..].starts_with("(es)")
    })
}

fn is_outline_line(text: &str) -> bool {
    let is_key = |key: &str| !key.is_empty() && !key.contains(char::is_whitespace);
    ["- ", "* ", "+ ", "• ", "◦ ", "▪ ", "– "]
        .iter()
        .any(|bullet| text.starts_with(bullet))
        || text.strip_suffix(':').is_some_and(is_key)
        || text.split_once(": ").is_some_and(|(key, _)| is_key(key))
}

fn has_indent_columns(lines: &[&MergedLine]) -> bool {
    let Some(char_width) = estimate_char_width(lines).map(f64::from) else {
        return false;
    };
    let mut lefts: Vec<f64> = lines.iter().map(|line| f64::from(line.rect.x)).collect();
    lefts.sort_by(f64::total_cmp);
    lefts
        .windows(2)
        .all(|pair| pair[1] - pair[0] <= (MAX_INDENT_CHARS + 0.5) * char_width)
}

fn is_aligned(lines: &[&MergedLine]) -> bool {
    let Some(slack) = estimate_char_width(lines).map(f64::from) else {
        return false;
    };
    let left = |line: &MergedLine| f64::from(line.rect.x);
    let right = |line: &MergedLine| left(line) + f64::from(line.rect.width);
    let centre = |line: &MergedLine| (left(line) + right(line)) / 2.0;
    let range = |lines: &[&MergedLine], edge: &dyn Fn(&MergedLine) -> f64| {
        lines
            .iter()
            .map(|line| edge(line))
            .fold((f64::MAX, f64::MIN), |(low, high), at| {
                (low.min(at), high.max(at))
            })
    };
    let same = |lines: &[&MergedLine], edge: &dyn Fn(&MergedLine) -> f64| {
        let (low, high) = range(lines, edge);
        high - low <= slack
    };
    if same(lines, &right) || same(lines, &centre) {
        return true;
    }

    let (start, end) = (range(lines, &left).0, range(lines, &right).1);
    let set_in: Vec<&MergedLine> = lines
        .iter()
        .copied()
        .filter(|line| left(line) - start > slack)
        .collect();
    let heads_the_block = lines.first().is_some_and(|line| left(line) - start > slack)
        && set_in.iter().all(|line| {
            (centre(line) - (start + end) / 2.0).abs() <= slack || end - right(line) <= slack
        });
    let ends_together = set_in.len() > 1 && same(&set_in, &right) && !same(&set_in, &left);
    heads_the_block || ends_together
}

fn estimate_char_width(lines: &[&MergedLine]) -> Option<f32> {
    let mut widths: Vec<f32> = lines
        .iter()
        .filter_map(|line| {
            let chars = line.text.chars().count();
            (chars >= 4 && line.rect.width > 0).then_some(line.rect.width as f32 / chars as f32)
        })
        .collect();
    if widths.is_empty() {
        widths = lines
            .iter()
            .filter_map(|line| {
                let chars = line.text.chars().count();
                (chars >= 1 && line.rect.width > 0).then_some(line.rect.width as f32 / chars as f32)
            })
            .collect();
    }
    if widths.is_empty() {
        return None;
    }
    widths.sort_by(f32::total_cmp);
    let median = widths[widths.len() / 2];
    (median.is_finite() && median > 0.0).then_some(median)
}

fn normalise_ellipses(text: &str) -> String {
    if !text.contains('\u{2026}') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '.' || ch == '\u{2026}' {
            let mut run = String::new();
            let mut has_ellipsis = ch == '\u{2026}';
            run.push(ch);
            while let Some(&next) = chars.peek() {
                if next == '.' || next == '\u{2026}' {
                    if next == '\u{2026}' {
                        has_ellipsis = true;
                    }
                    run.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if has_ellipsis {
                out.push('\u{2026}');
            } else {
                out.push_str(&run);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub fn misses_letters(text: &str) -> bool {
    has_unread_letters(text)
        && !crate::ocr_vision::is_available()
        && !crate::ocr_windows::is_available()
}

fn has_unread_letters(text: &str) -> bool {
    text.split_whitespace()
        .filter(|word| !word.contains(['/', '=']))
        .any(|word| {
            word.match_indices('?')
                .any(|(at, _)| word[at + 1..].starts_with(char::is_alphabetic))
        })
}

pub fn with_codes(text: &str, codes: &[Code]) -> String {
    let values = codes::values(codes);
    if values.is_empty() {
        text.to_owned()
    } else if text.trim().is_empty() {
        values
    } else {
        format!("{}\n{values}", text.trim_end())
    }
}

pub fn store_text(
    library: &LibraryState,
    id: i64,
    lines: &[OcrLine],
    image: &RgbaImage,
) -> LibraryResult<String> {
    library.lock().set_ocr_lines(id, lines)?;
    let text = lines_text(lines);
    let codes = codes::decode(image);
    if codes.is_empty() {
        return Ok(text);
    }
    let full = with_codes(&text, &codes);
    library.lock().set_ocr_text(id, &full)?;
    Ok(full)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum OcrStatus {
    Idle,
    Working { pending: u32 },
    Failed { message: String },
}

pub struct OcrState {
    wake: Mutex<Sender<()>>,
    status: Mutex<OcrStatus>,
}

impl OcrState {
    fn new(wake: Sender<()>) -> Self {
        Self {
            wake: Mutex::new(wake),
            status: Mutex::new(OcrStatus::Idle),
        }
    }

    pub fn status(&self) -> OcrStatus {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn wake(&self) {
        let _ = self
            .wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .send(());
    }
}

const OVERLAY_POLL: Duration = Duration::from_millis(100);
const QUIET: Duration = Duration::from_secs(60);

pub fn start(app: &AppHandle, models: PathBuf) {
    let (sender, receiver) = mpsc::channel();
    app.manage(OcrState::new(sender));
    app.manage(TextOcr::new(models));
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("grab-it-ocr".into())
        .spawn(move || run(&app, &receiver));
    if let Err(err) = spawned {
        eprintln!("Grab-it: could not start OCR: {err}");
    }
}

pub struct TextOcr {
    models: PathBuf,
    loaded: Mutex<Option<Loaded>>,
}

struct Loaded {
    engine: Arc<Ocr>,
    used: Instant,
}

impl TextOcr {
    pub fn new(models: PathBuf) -> Self {
        Self {
            models,
            loaded: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Loaded>> {
        self.loaded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn engine(&self) -> OcrResult<Arc<Ocr>> {
        let mut loaded = self.lock();
        let engine = match loaded.as_ref() {
            Some(loaded) => Arc::clone(&loaded.engine),
            None => {
                let started = Instant::now();
                let engine = Arc::new(Ocr::load(&self.models)?);
                crate::overlay::trace(format_args!(
                    "text engine loaded in {:?}",
                    started.elapsed()
                ));
                engine
            }
        };
        *loaded = Some(Loaded {
            engine: Arc::clone(&engine),
            used: Instant::now(),
        });
        Ok(engine)
    }

    fn quiet_in(&self, now: Instant) -> Option<Duration> {
        self.lock()
            .as_ref()
            .map(|loaded| QUIET.saturating_sub(now.saturating_duration_since(loaded.used)))
    }

    fn release(&self) {
        drop(self.lock().take());
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        unsafe {
            libc::malloc_trim(0);
        }
    }
}

pub fn read_now(app: &AppHandle, image: &image::RgbaImage) -> OcrResult<Vec<OcrLine>> {
    let engine = app.state::<TextOcr>().engine()?;
    let read = engine.read_picture(image);
    wake(app);
    read
}

pub fn wake(app: &AppHandle) {
    if let Some(state) = app.try_state::<OcrState>() {
        state.wake();
    }
}

fn set_status(app: &AppHandle, status: OcrStatus) {
    let Some(state) = app.try_state::<OcrState>() else {
        return;
    };
    {
        let mut current = state
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current == status {
            return;
        }
        *current = status.clone();
    }
    let _ = app.emit(OCR_STATUS_EVENT, status);
}

fn wait(receiver: &Receiver<()>, ocr: &TextOcr, until: Option<Instant>) -> bool {
    loop {
        let now = Instant::now();
        let left = until.map(|until| until.saturating_duration_since(now));
        if left == Some(Duration::ZERO) {
            break;
        }
        let quiet = ocr.quiet_in(now);
        let woken = match quiet.into_iter().chain(left).min() {
            Some(left) => receiver.recv_timeout(left),
            None => receiver.recv().map_err(RecvTimeoutError::from),
        };
        match woken {
            Ok(()) => break,
            Err(RecvTimeoutError::Disconnected) => return false,
            Err(RecvTimeoutError::Timeout) => {
                if ocr.quiet_in(Instant::now()) == Some(Duration::ZERO) {
                    ocr.release();
                }
            }
        }
    }
    while receiver.try_recv().is_ok() {}
    true
}

fn finish(
    library: &LibraryState,
    job: &OcrJob,
    read: OcrResult<(Vec<OcrLine>, RgbaImage)>,
    away: &mut Away,
) -> LibraryResult<bool> {
    match read {
        Ok((lines, image)) => store_text(library, job.id, &lines, &image).map(|_| true),
        Err(OcrError::Image(err)) if is_away(&err, &job.path) => {
            if away.is_first_try() {
                eprintln!(
                    "Grab-it: could not reach {}, trying again later: {err}",
                    job.path.display()
                );
            }
            away.add(job.id, Instant::now());
            Ok(false)
        }
        Err(err) => {
            eprintln!("Grab-it: could not OCR {}: {err}", job.path.display());
            library.lock().mark_ocr_failed(job.id).map(|()| true)
        }
    }
}

fn run(app: &AppHandle, receiver: &Receiver<()>) {
    let engines = app.state::<TextOcr>();
    let mut away = Away::default();
    loop {
        let library = app.state::<LibraryState>();
        let next = library.lock().next_for_ocr_except(away.ids(Instant::now()));
        let job = match next {
            Ok(Some(job)) => job,
            Ok(None) => {
                set_status(app, OcrStatus::Idle);
                if !wait(receiver, &engines, away.queue_is_empty()) {
                    return;
                }
                continue;
            }
            Err(err) => {
                eprintln!("Grab-it: could not read the OCR queue: {err}");
                set_status(app, OcrStatus::Idle);
                if !wait(receiver, &engines, None) {
                    return;
                }
                continue;
            }
        };

        let ocr = match engines.engine() {
            Ok(ocr) => ocr,
            Err(err) => {
                eprintln!("Grab-it: {err}");
                set_status(
                    app,
                    OcrStatus::Failed {
                        message: err.to_string(),
                    },
                );
                if !wait(receiver, &engines, None) {
                    return;
                }
                continue;
            }
        };
        while crate::overlay::is_open(app) {
            thread::sleep(OVERLAY_POLL);
        }

        let pending = library.lock().pending_ocr_count().unwrap_or(1);
        set_status(app, OcrStatus::Working { pending });
        let read = ocr.read_capture(&job.path);
        match finish(&library, &job, read, &mut away) {
            Ok(false) => {}
            Ok(true) => {
                let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
                crate::ai::wake(app);
            }
            Err(crate::library::LibraryError::NotFound(_)) => {}
            Err(err) => {
                eprintln!("Grab-it: could not store OCR text: {err}");
                set_status(app, OcrStatus::Idle);
                if !wait(receiver, &engines, None) {
                    return;
                }
            }
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn ocr_status(state: State<'_, OcrState>) -> OcrStatus {
    state.status()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::OnceLock;

    pub const FIXTURE_WORD: &str = "pineapple";

    pub fn fixture_png() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("ocr-pineapple.png")
    }

    pub fn bundled_models_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(MODELS_DIR)
    }

    pub fn engine() -> &'static Ocr {
        static ENGINE: OnceLock<Ocr> = OnceLock::new();
        ENGINE.get_or_init(|| Ocr::load(&bundled_models_dir()).expect("load the ocrs models"))
    }

    pub fn email_rows(columns: u32, rows: u32) -> image::RgbImage {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("ocr-email-row.png");
        let row = image::open(fixture).unwrap().into_rgb8();
        let mut page = image::RgbImage::new(columns * row.width(), rows * row.height());
        image::imageops::tile(&mut page, &row);
        page
    }

    pub fn emails_read(lines: &[OcrLine]) -> usize {
        lines
            .iter()
            .map(|line| line.text.matches("user1001@example.com").count())
            .sum()
    }

    #[test]
    fn ocrs_reads_small_text_in_a_tall_capture() {
        let lines = engine().read_with_ocrs(&email_rows(2, 260)).unwrap();
        let found = emails_read(&lines);
        assert!((500..=520).contains(&found), "{found} of 520");
    }

    #[test]
    fn the_engine_is_shared_and_released_after_a_quiet_minute() {
        let ocr = TextOcr::new(bundled_models_dir());
        assert!(ocr.quiet_in(Instant::now()).is_none());
        let first = ocr.engine().unwrap();
        assert!(Arc::ptr_eq(&first, &ocr.engine().unwrap()));
        let now = Instant::now();
        assert!(ocr.quiet_in(now).unwrap() > QUIET - Duration::from_secs(1));
        assert_eq!(ocr.quiet_in(now + QUIET), Some(Duration::ZERO));
        ocr.release();
        assert!(ocr.quiet_in(now).is_none());
        assert!(!first.read_capture(&fixture_png()).unwrap().0.is_empty());
    }

    #[test]
    fn waiting_ends_with_a_wake_or_when_nobody_can_wake_it() {
        let ocr = TextOcr::new(PathBuf::new());
        let (sender, receiver) = mpsc::channel();
        sender.send(()).unwrap();
        sender.send(()).unwrap();
        assert!(wait(&receiver, &ocr, None));
        assert!(receiver.try_recv().is_err());
        assert!(wait(&receiver, &ocr, Some(Instant::now())));
        let soon = Instant::now() + Duration::from_millis(20);
        assert!(wait(&receiver, &ocr, Some(soon)));
        assert!(Instant::now() >= soon);
        drop(sender);
        assert!(!wait(&receiver, &ocr, None));
    }

    #[test]
    fn models_dir_defaults_to_the_resource_dir() {
        if std::env::var_os(MODELS_DIR_ENV).is_none() {
            assert_eq!(
                models_dir(Path::new("/resources")),
                Path::new("/resources").join(MODELS_DIR)
            );
        }
    }

    const MODEL_SHA256: [(&str, &str); 2] = [
        (
            "text-detection.onnx",
            "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
        ),
        (
            "text-recognition.onnx",
            "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5",
        ),
    ];

    #[test]
    fn the_bundled_models_match_their_checksums() {
        use sha2::{Digest, Sha256};
        assert_eq!(MODEL_SHA256.map(|(file, _)| file), MODELS);
        for (file, expected) in MODEL_SHA256 {
            let bytes = fs::read(bundled_models_dir().join(file)).unwrap();
            let actual: String = Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            assert_eq!(actual, expected, "{file}");
        }
    }

    #[test]
    fn the_bundle_ships_every_model_and_its_licence() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let resources = &config["bundle"]["resources"];
        for file in MODELS.into_iter().chain(["LICENSE.md"]) {
            let path = format!("{MODELS_DIR}/{file}");
            assert_eq!(resources[&path], path.as_str(), "bundle.resources");
        }
    }

    #[test]
    fn a_missing_model_is_a_model_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let err = Ocr::load(dir.path()).err().expect("no models to load");
        assert!(matches!(err, OcrError::Model(_)), "got {err:?}");
        assert!(err.to_string().contains("text-detection.onnx"), "{err}");
    }

    #[test]
    fn the_downloaded_models_are_removed() {
        let data = tempfile::TempDir::new().unwrap();
        let dir = data.path().join(MODELS_DIR);
        fs::create_dir_all(&dir).unwrap();
        for name in [
            "text-detection.onnx",
            "text-recognition.onnx",
            "text-recognition.onnx.part-123-0",
        ] {
            fs::write(dir.join(name), b"model").unwrap();
        }
        remove_downloaded_models(data.path());
        assert!(!dir.exists());
    }

    #[test]
    fn other_files_beside_the_downloaded_models_are_kept() {
        let data = tempfile::TempDir::new().unwrap();
        let dir = data.path().join(MODELS_DIR);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("text-detection.onnx"), b"model").unwrap();
        fs::write(dir.join("notes.txt"), b"mine").unwrap();
        remove_downloaded_models(data.path());
        assert!(!dir.join("text-detection.onnx").exists());
        assert!(dir.join("notes.txt").is_file());
        remove_downloaded_models(&data.path().join("nowhere"));
    }

    #[test]
    fn ocrs_reads_the_fixture_word() {
        let image = image::open(fixture_png()).unwrap().into_rgb8();
        let text = lines_text(&engine().read_with_ocrs(&image).unwrap());
        assert!(
            text.to_lowercase().contains(FIXTURE_WORD),
            "ocrs read {text:?}"
        );
    }

    #[test]
    fn letters_ocrs_does_not_know_are_noticed() {
        let fixture = fixture_png().with_file_name("ocr-accents.png");
        let image = image::open(fixture).unwrap().into_rgb8();
        let text = lines_text(&engine().read_with_ocrs(&image).unwrap());
        assert!(has_unread_letters(&text), "ocrs read {text:?}");

        for text in ["D?j? pay?, tr?s bien", "El ni?o", "??p"] {
            assert!(has_unread_letters(text), "{text}");
        }
        for text in [
            "Are you there? Yes",
            "a ? b : c",
            "x?.y ?? z",
            "https://example.com/find?q=1",
            "What??",
            "",
        ] {
            assert!(!has_unread_letters(text), "{text}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_engine_misses_no_letters() {
        assert!(!misses_letters("Gr??e ?bertragen"));
    }

    #[test]
    fn the_fixture_word_has_a_box_between_its_neighbours() {
        let (lines, image) = engine().read_capture(&fixture_png()).unwrap();
        let words: Vec<&OcrWord> = lines.iter().flat_map(|line| &line.words).collect();
        let index = words
            .iter()
            .position(|word| word.text.to_lowercase() == FIXTURE_WORD)
            .unwrap_or_else(|| panic!("no word {FIXTURE_WORD:?} in {lines:?}"));
        assert!(
            index > 0 && index + 1 < words.len(),
            "{FIXTURE_WORD:?} is not between two words: {words:?}"
        );
        let (before, word, after) = (
            &words[index - 1].rect,
            &words[index].rect,
            &words[index + 1].rect,
        );

        let (width, height) = image.dimensions();
        assert!(word.width > 0 && word.height > 0, "{word:?}");
        assert!(word.x >= 0 && word.y >= 0, "{word:?}");
        assert!(word.x.unsigned_abs() + word.width <= width, "{word:?}");
        assert!(word.y.unsigned_abs() + word.height <= height, "{word:?}");

        assert!(
            before.x + before.width as i32 <= word.x,
            "{before:?} {word:?}"
        );
        assert!(word.x + word.width as i32 <= after.x, "{word:?} {after:?}");
        let line = lines
            .iter()
            .find(|line| line.words.iter().any(|w| w.rect == *word))
            .unwrap();
        assert!(line.rect.x <= before.x && line.rect.y <= word.y, "{line:?}");
        assert!(
            line.rect.x + line.rect.width as i32 >= after.x + after.width as i32,
            "{line:?}"
        );
    }

    #[test]
    fn lines_join_into_text_one_per_line() {
        assert_eq!(lines_text(&[]), "");
        assert_eq!(
            lines_text(&[line("Order pineapple"), line("today")]),
            "Order pineapple\ntoday"
        );
    }

    fn boxed_line(text: &str, x: i32, y: i32, width: u32, height: u32) -> OcrLine {
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        OcrLine {
            text: text.to_owned(),
            rect,
            words: vec![OcrWord {
                text: text.to_owned(),
                rect,
            }],
        }
    }

    #[test]
    fn lines_text_merges_split_same_baseline_fragments() {
        let lines = vec![
            boxed_line("if", 195, 227, 38, 27),
            boxed_line("!items.is_empty() {", 227, 225, 325, 39),
        ];
        assert_eq!(lines_text(&lines), "if !items.is_empty() {");
        let lines = vec![
            boxed_line("合計", 100, 20, 60, 30),
            boxed_line("金額", 165, 20, 60, 30),
        ];
        assert_eq!(lines_text(&lines), "合計金額");
    }

    #[test]
    fn lines_text_keeps_spaced_button_labels_separate_and_unindented() {
        let lines = vec![
            boxed_line("Confirm & Save", 94, 490, 194, 26),
            boxed_line("Cancel (Esc)", 358, 491, 159, 27),
            boxed_line("More options…..", 587, 490, 188, 28),
            boxed_line(
                "Path: /Users/demo/notes — 3 items (100% synced)",
                64,
                550,
                625,
                34,
            ),
        ];
        assert_eq!(
            lines_text(&lines),
            "Confirm & Save\nCancel (Esc)\nMore options…\nPath: /Users/demo/notes — 3 items (100% synced)"
        );
    }

    #[test]
    fn lines_text_emits_blank_lines_for_paragraphs_and_columns() {
        let paragraphs = vec![
            boxed_line("First paragraph line one.", 69, 73, 1440, 32),
            boxed_line("First paragraph line two.", 69, 117, 931, 31),
            boxed_line("Second paragraph line one.", 69, 208, 1407, 37),
            boxed_line("Second paragraph line two.", 68, 253, 488, 32),
        ];
        assert_eq!(
            lines_text(&paragraphs),
            "First paragraph line one.\nFirst paragraph line two.\n\nSecond paragraph line one.\nSecond paragraph line two."
        );

        let columns = vec![
            boxed_line("Left Column Heading", 68, 68, 304, 36),
            boxed_line("First line on the left side.", 68, 130, 322, 31),
            boxed_line("Right Column Heading", 856, 73, 321, 31),
            boxed_line("First line on the right side.", 854, 133, 339, 29),
        ];
        assert_eq!(
            lines_text(&columns),
            "Left Column Heading\nFirst line on the left side.\n\nRight Column Heading\nFirst line on the right side."
        );

        let tight_columns = vec![
            boxed_line("Left line one.", 68, 100, 260, 32),
            boxed_line("Left line two.", 68, 136, 260, 32),
            boxed_line("Right Heading", 856, 100, 260, 40),
            boxed_line("Right line two.", 856, 146, 260, 32),
        ];
        assert_eq!(
            lines_text(&tight_columns),
            "Left line one.\nLeft line two.\n\nRight Heading\nRight line two."
        );
    }

    #[test]
    fn lines_text_reconstructs_code_indentation_from_x_offsets() {
        let lines = vec![
            boxed_line("fn demo() {", 67, 70, 180, 33),
            boxed_line("let items = vec![1];", 99, 110, 320, 33),
            boxed_line("if !items.is_empty() {", 131, 150, 352, 33),
            boxed_line("return items;", 195, 190, 208, 33),
            boxed_line("}", 131, 230, 16, 33),
            boxed_line("}", 67, 270, 16, 33),
        ];
        assert_eq!(
            lines_text(&lines),
            "fn demo() {\n  let items = vec![1];\n    if !items.is_empty() {\n        return items;\n    }\n}"
        );
    }

    fn placed(lines: &[(&str, i32)]) -> Vec<OcrLine> {
        lines
            .iter()
            .zip(0..)
            .map(|(&(text, column), row)| {
                let width = 10 * text.chars().count() as u32;
                boxed_line(text, 50 + 10 * column, 40 * row, width, 30)
            })
            .collect()
    }

    #[test]
    fn lines_text_puts_no_spaces_before_centred_or_right_aligned_lines() {
        for lines in [
            placed(&[
                ("Delete 3 files?", 18),
                (
                    "They move to the Trash, where you can still get them back.",
                    0,
                ),
            ]),
            placed(&[
                ("Name:", 9),
                ("Email address:", 0),
                ("Phone:", 8),
                ("Company:", 6),
            ]),
            placed(&[
                ("Are you coming tonight?", 0),
                ("Yes, about eight", 30),
                ("Great", 0),
                ("See you", 39),
            ]),
            placed(&[("Remove file(s)", 5), ("You cannot undo this step.", 0)]),
            placed(&[("1,250", 0), ("340", 2), ("75", 3), ("12", 3)]),
            placed(&[
                ("Your plan", 7),
                ("Three recordings a day", 0),
                ("Help by email", 0),
            ]),
            placed(&[
                ("Are you coming tonight?", 0),
                ("Yes, I will be there", 7),
                ("Great, see you then", 0),
                ("On my way now", 14),
            ]),
        ] {
            let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
            assert_eq!(lines_text(&lines), text.join("\n"));
        }
    }

    #[test]
    fn lines_text_keeps_the_indentation_of_code_and_outlines() {
        for lines in [
            &[
                ("def total(items):", 0),
                ("result = 0", 4),
                ("for item in items:", 4),
                ("result += item", 8),
                ("return result", 4),
            ][..],
            &[("if ready:", 0), ("start()", 4)],
            &[
                ("jobs:", 0),
                ("build:", 2),
                ("runs-on: ubuntu-latest", 4),
                ("steps:", 4),
                ("- uses: actions/checkout@v4", 6),
            ],
            &[
                ("{", 0),
                ("\"name\": \"grab-it\",", 2),
                ("\"private\": true", 2),
                ("}", 0),
            ],
            &[("<ul>", 0), ("<li>One</li>", 2), ("</ul>", 0)],
            &[
                ("• Fruit", 0),
                ("• Apples and pears", 4),
                ("• Vegetables", 0),
            ],
            &[("for f in *.txt; do", 0), ("echo \"$f\"", 2), ("done", 0)],
            &[
                ("if [ -f notes.txt ]; then", 0),
                ("cat notes.txt", 2),
                ("else", 0),
                ("touch notes.txt", 2),
                ("fi", 0),
            ],
            &[
                ("SELECT", 0),
                ("name,", 4),
                ("total", 4),
                ("FROM orders", 0),
                ("WHERE", 0),
                ("total > 100", 4),
                ("AND paid", 4),
            ],
            &[
                ("Fruit", 0),
                ("Apples", 4),
                ("Green ones", 8),
                ("Pears", 4),
                ("Vegetables", 0),
            ],
            &[("Fruit", 0), ("Apples and pears", 4), ("Vegetables", 0)],
        ] {
            let expected: Vec<String> = lines
                .iter()
                .map(|(text, column)| format!("{}{text}", " ".repeat(*column as usize)))
                .collect();
            assert_eq!(lines_text(&placed(lines)), expected.join("\n"));
        }
    }

    #[test]
    fn lines_text_normalises_malformed_ellipses_without_touching_ascii_dots() {
        assert_eq!(normalise_ellipses("More options….."), "More options…");
        assert_eq!(normalise_ellipses("Wait..…."), "Wait…");
        assert_eq!(normalise_ellipses("Check alerts..."), "Check alerts...");
        assert_eq!(normalise_ellipses("for i in 0..10"), "for i in 0..10");
        assert_eq!(lines_text(&[line("More options…..")]), "More options…");
    }

    #[test]
    fn lines_serialize_flat_and_camel_case() {
        let stored = OcrLine {
            text: "Hi there".into(),
            rect: Rect {
                x: 1,
                y: 2,
                width: 30,
                height: 4,
            },
            words: vec![OcrWord {
                text: "Hi".into(),
                rect: Rect {
                    x: 1,
                    y: 2,
                    width: 10,
                    height: 4,
                },
            }],
        };
        let json = serde_json::json!([{
            "text": "Hi there", "x": 1, "y": 2, "width": 30, "height": 4,
            "words": [{ "text": "Hi", "x": 1, "y": 2, "width": 10, "height": 4 }],
        }]);
        assert_eq!(serde_json::to_value([&stored]).unwrap(), json);
        assert_eq!(
            serde_json::from_value::<Vec<OcrLine>>(json).unwrap(),
            vec![stored]
        );
    }

    pub fn line(text: &str) -> OcrLine {
        let rect = Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        OcrLine {
            text: text.to_owned(),
            rect,
            words: text
                .split(' ')
                .map(|word| OcrWord {
                    text: word.to_owned(),
                    rect,
                })
                .collect(),
        }
    }

    #[test]
    fn code_values_follow_the_text_one_per_line() {
        let qr = Code::new("QR code", "https://example.com/menu");
        let bar = Code::new("Code 128", "GRAB-IT 0043");
        assert_eq!(
            with_codes("Scan for the menu", &[qr.clone(), bar.clone()]),
            "Scan for the menu\nhttps://example.com/menu\nGRAB-IT 0043"
        );
        assert_eq!(
            with_codes("Scan for the menu\n", std::slice::from_ref(&qr)),
            "Scan for the menu\nhttps://example.com/menu"
        );
    }

    #[test]
    fn code_values_alone_when_there_is_no_text() {
        let codes = [
            Code::new("QR code", "first"),
            Code::new("Code 128", "second"),
        ];
        assert_eq!(with_codes("", &codes), "first\nsecond");
        assert_eq!(with_codes(" \n ", &codes), "first\nsecond");
    }

    #[test]
    fn text_is_unchanged_without_codes() {
        assert_eq!(
            with_codes("Order pineapple today", &[]),
            "Order pineapple today"
        );
        assert_eq!(with_codes("", &[]), "");
    }

    fn library_with_a_capture(dir: &Path) -> (LibraryState, i64) {
        let originals = dir.join(crate::capture::ORIGINALS_DIR);
        fs::create_dir_all(&originals).unwrap();
        let png = originals.join("Grab-it 2026-03-07 09-00-00.png");
        fs::copy(fixture_png(), &png).unwrap();
        let mut library = crate::library::Library::open_in_memory().unwrap();
        let id = library.add_capture(&png).unwrap().id;
        (LibraryState::new(library), id)
    }

    fn stored(library: &LibraryState, id: i64) -> crate::library::ShotText {
        library.lock().text(id).unwrap()
    }

    #[test]
    fn a_capture_is_stored_with_the_values_of_its_codes() {
        use crate::codes::tests::{canvas, draw};
        let dir = tempfile::TempDir::new().unwrap();
        let (library, id) = library_with_a_capture(dir.path());
        let mut image = canvas(400, 400);
        let qr = draw(
            "https://example.com/ticket",
            rxing::BarcodeFormat::QR_CODE,
            260,
            260,
        );
        image::imageops::overlay(&mut image, &qr, 70, 70);
        let text = store_text(&library, id, &[line("Your ticket")], &image).unwrap();
        assert_eq!(text, "Your ticket\nhttps://example.com/ticket");
        assert_eq!(
            stored(&library, id),
            crate::library::ShotText::Read { text }
        );
        assert_eq!(
            library.lock().lines(id).unwrap(),
            Some(vec![line("Your ticket")])
        );
    }

    #[test]
    fn a_capture_without_codes_is_stored_with_its_text_alone() {
        use crate::codes::tests::canvas;
        let dir = tempfile::TempDir::new().unwrap();
        let (library, id) = library_with_a_capture(dir.path());
        let lines = [line("Order pineapple today")];
        let text = store_text(&library, id, &lines, &canvas(300, 200)).unwrap();
        assert_eq!(text, "Order pineapple today");
        assert_eq!(
            stored(&library, id),
            crate::library::ShotText::Read { text }
        );
        assert_eq!(library.lock().lines(id).unwrap(), Some(lines.to_vec()));
    }

    #[test]
    fn a_capture_waits_while_its_folder_is_away() {
        let dir = tempfile::TempDir::new().unwrap();
        let (library, id) = library_with_a_capture(dir.path());
        let originals = dir.path().join(crate::capture::ORIGINALS_DIR);
        let elsewhere = dir.path().join("elsewhere");
        let mut away = Away::default();
        let now = Instant::now();
        let mut read_next = |now: Instant| {
            let job = library.lock().next_for_ocr_except(away.ids(now)).unwrap()?;
            let read = engine().read_capture(&job.path);
            Some(finish(&library, &job, read, &mut away).unwrap())
        };

        fs::rename(&originals, &elsewhere).unwrap();
        assert_eq!(read_next(now), Some(false));
        assert_eq!(read_next(now), None);
        assert_eq!(stored(&library, id), crate::library::ShotText::Waiting);

        fs::rename(&elsewhere, &originals).unwrap();
        assert_eq!(read_next(now + Duration::from_secs(6)), Some(true));
        assert!(matches!(
            stored(&library, id),
            crate::library::ShotText::Read { text } if text.to_lowercase().contains(FIXTURE_WORD)
        ));
    }

    #[test]
    fn a_broken_capture_is_given_up() {
        let dir = tempfile::TempDir::new().unwrap();
        let (library, id) = library_with_a_capture(dir.path());
        let job = library.lock().next_for_ocr().unwrap().unwrap();
        fs::write(&job.path, b"not a picture").unwrap();
        let read = engine().read_capture(&job.path);
        assert!(finish(&library, &job, read, &mut Away::default()).unwrap());
        assert_eq!(stored(&library, id), crate::library::ShotText::Failed);
    }

    #[test]
    fn a_deleted_capture_is_not_decoded() {
        use crate::codes::tests::canvas;
        let library = LibraryState::new(crate::library::Library::open_in_memory().unwrap());
        assert!(matches!(
            store_text(&library, 42, &[line("gone")], &canvas(10, 10)),
            Err(crate::library::LibraryError::NotFound(42))
        ));
    }

    #[test]
    fn a_blank_image_has_no_text() {
        let dir = tempfile::TempDir::new().unwrap();
        let blank = dir.path().join("blank.png");
        image::RgbImage::from_pixel(200, 80, image::Rgb([255, 255, 255]))
            .save(&blank)
            .unwrap();
        assert_eq!(engine().read_capture(&blank).unwrap().0, vec![]);
    }

    #[test]
    fn text_on_a_clear_background_is_read_whatever_its_colour() {
        let fixture = image::open(fixture_png()).unwrap().into_luma8();
        let (width, height) = fixture.dimensions();
        let written = |shades: &[u8]| {
            let height = height * shades.len() as u32;
            RgbaImage::from_fn(width, height, |x, y| {
                let shade = shades[(y / fixture.height()) as usize];
                let ink = 255 - fixture.get_pixel(x, y % fixture.height()).0[0];
                let shade = if ink == 0 { 0 } else { shade };
                image::Rgba([shade, shade, shade, ink])
            })
        };
        for shades in [&[0][..], &[70], &[255], &[0, 255], &[255, 0]] {
            let image = written(shades);
            let words = |lines: Vec<OcrLine>| {
                lines_text(&lines)
                    .to_lowercase()
                    .matches(FIXTURE_WORD)
                    .count()
            };
            let read = engine().read_picture(&image).unwrap();
            assert_eq!(words(read), shades.len(), "{shades:?}");
            let ocrs: usize = papers(&image)
                .into_iter()
                .map(|paper| words(engine().read_with_ocrs(&on_paper(&image, paper)).unwrap()))
                .sum();
            assert_eq!(ocrs, shades.len(), "{shades:?} with ocrs");
        }
    }

    #[test]
    fn a_missing_image_is_an_image_error() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-capture.png");
        assert!(matches!(
            engine().read_capture(&missing),
            Err(OcrError::Image(_))
        ));
    }

    #[test]
    fn statuses_serialize_for_the_frontend() {
        assert_eq!(
            serde_json::to_value(OcrStatus::Working { pending: 3 }).unwrap(),
            serde_json::json!({ "state": "working", "pending": 3 })
        );
        assert_eq!(
            serde_json::to_value(OcrStatus::Idle).unwrap(),
            serde_json::json!({ "state": "idle" })
        );
    }
}
