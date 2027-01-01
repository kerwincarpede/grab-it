use std::{
    fmt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use image::{GenericImageView, RgbaImage, SubImage, imageops::FilterType};
use rayon::prelude::*;
use rten::{Model, RunOptions};
use rten_tensor::{NdTensor, prelude::*};
use tauri::Manager;

use crate::capture::Rect;
use crate::rt::AppHandle;

pub const MODELS_DIR: &str = "face-models";
pub const MODELS_DIR_ENV: &str = "GRAB_IT_FACE_MODELS";
pub const MODEL: &str = "version-RFB-320.onnx";
const INPUT_NODE: &str = "input";
const SCORES_NODE: &str = "scores";
const LOCATIONS_NODE: &str = "460";
const CENTER_VARIANCE: f32 = 0.1;
const SIZE_VARIANCE: f32 = 0.2;

const INPUT_WIDTH: u32 = 320;
const INPUT_HEIGHT: u32 = 240;
pub const MIN_SCORE: f32 = 0.7;
pub const NMS_IOU: f32 = 0.3;
const MOSTLY: f32 = 0.7;
const SHARP_MAX_EDGE: u32 = 2048;
const MAX_SQUEEZE: f32 = 2.;
const MAX_FACE_RATIO: f32 = 1.5;
const CUT_MARGIN: f32 = 2.;
const PLAIN_RANGE: u8 = 16;
const MAX_CREW: usize = 8;

#[derive(Debug)]
pub enum FaceError {
    Model(String),
    Engine(String),
}

impl fmt::Display for FaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(err) => write!(f, "could not load the face detection model: {err}"),
            Self::Engine(err) => write!(f, "face detection failed: {err}"),
        }
    }
}

impl std::error::Error for FaceError {}

pub type FaceResult<T> = std::result::Result<T, FaceError>;

pub fn models_dir(resources: &Path) -> PathBuf {
    match std::env::var_os(MODELS_DIR_ENV) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => resources.join(MODELS_DIR),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detection {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub score: f32,
}

impl Detection {
    fn area(&self) -> f32 {
        (self.x2 - self.x1).max(0.) * (self.y2 - self.y1).max(0.)
    }

    fn overlap(&self, other: &Detection) -> f32 {
        let width = (self.x2.min(other.x2) - self.x1.max(other.x1)).max(0.);
        let height = (self.y2.min(other.y2) - self.y1.max(other.y1)).max(0.);
        width * height
    }

    fn is_inside(&self, other: &Detection) -> bool {
        self.overlap(other) >= MOSTLY * self.area()
    }

    pub fn iou(&self, other: &Detection) -> f32 {
        let overlap = self.overlap(other);
        let union = self.area() + other.area() - overlap;
        if union <= 0. { 0. } else { overlap / union }
    }

    fn in_window(self, (x, y): (u32, u32), (width, height): (u32, u32)) -> Option<Detection> {
        let place = |near: f32, far: f32, start: u32, window: u32, length: u32| {
            let (near, far) = (near * window as f32, far * window as f32);
            let cut = (start > 0 && near < CUT_MARGIN)
                || (start + window < length && far > window as f32 - CUT_MARGIN);
            let on_page = |edge: f32| (edge + start as f32) / length as f32;
            (!cut).then(|| (on_page(near), on_page(far)))
        };
        let (x1, x2) = place(self.x1, self.x2, x, INPUT_WIDTH, width)?;
        let (y1, y2) = place(self.y1, self.y2, y, INPUT_HEIGHT, height)?;
        Some(Detection {
            x1,
            y1,
            x2,
            y2,
            score: self.score,
        })
    }

    pub fn to_rect(self, (width, height): (u32, u32)) -> Rect {
        let (w, h) = (width as f32, height as f32);
        let left = (self.x1.clamp(0., 1.) * w).floor();
        let top = (self.y1.clamp(0., 1.) * h).floor();
        let right = (self.x2.clamp(0., 1.) * w).ceil();
        let bottom = (self.y2.clamp(0., 1.) * h).ceil();
        Rect {
            x: left as i32,
            y: top as i32,
            width: (right - left).max(0.) as u32,
            height: (bottom - top).max(0.) as u32,
        }
    }
}

pub fn priors() -> Vec<[f32; 4]> {
    const FEATURE_MAPS: [(u32, u32); 4] = [(40, 30), (20, 15), (10, 8), (5, 4)];
    const MIN_BOXES: [&[f32]; 4] = [
        &[10., 16., 24.],
        &[32., 48.],
        &[64., 96.],
        &[128., 192., 256.],
    ];
    let mut priors = Vec::new();
    for ((columns, rows), sizes) in FEATURE_MAPS.into_iter().zip(MIN_BOXES) {
        for row in 0..rows {
            for column in 0..columns {
                for size in sizes {
                    priors.push(
                        [
                            (column as f32 + 0.5) / columns as f32,
                            (row as f32 + 0.5) / rows as f32,
                            size / INPUT_WIDTH as f32,
                            size / INPUT_HEIGHT as f32,
                        ]
                        .map(|value| value.clamp(0., 1.)),
                    );
                }
            }
        }
    }
    priors
}

pub fn decode(offsets: [f32; 4], prior: [f32; 4], score: f32) -> Detection {
    let [cx, cy, width, height] = prior;
    let centre_x = offsets[0] * CENTER_VARIANCE * width + cx;
    let centre_y = offsets[1] * CENTER_VARIANCE * height + cy;
    let half_width = (offsets[2] * SIZE_VARIANCE).exp() * width / 2.;
    let half_height = (offsets[3] * SIZE_VARIANCE).exp() * height / 2.;
    Detection {
        x1: centre_x - half_width,
        y1: centre_y - half_height,
        x2: centre_x + half_width,
        y2: centre_y + half_height,
        score,
    }
}

pub fn suppress(mut detections: Vec<Detection>) -> Vec<Detection> {
    detections.retain(|detection| detection.score >= MIN_SCORE && detection.area() > 0.);
    detections.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Detection> = Vec::new();
    for detection in detections {
        if kept.iter().all(|better| better.iou(&detection) <= NMS_IOU) {
            kept.push(detection);
        }
    }
    let boxes = kept.clone();
    kept.retain(|detection| {
        !boxes
            .iter()
            .any(|other| other.area() > detection.area() && detection.is_inside(other))
    });
    kept
}

fn fits_whole((width, height): (u32, u32)) -> bool {
    let squeeze = (width * INPUT_HEIGHT) as f32 / (height * INPUT_WIDTH) as f32;
    (1. / MAX_SQUEEZE..=MAX_SQUEEZE).contains(&squeeze)
}

fn scales((width, height): (u32, u32)) -> Vec<f32> {
    let finest = if width.max(height) <= SHARP_MAX_EDGE {
        1.
    } else {
        2.
    };
    let widest = (width as f32 / INPUT_WIDTH as f32).min(height as f32 / INPUT_HEIGHT as f32);
    let mut scales: Vec<f32> = std::iter::successors(Some(finest), |scale| Some(scale * 2.))
        .take_while(|scale| *scale < widest)
        .collect();
    scales.push(widest.max(1.));
    scales
}

fn windows((width, height): (u32, u32)) -> Vec<(u32, u32)> {
    let starts = |length: u32, window: u32| -> Vec<u32> {
        let extra = length.saturating_sub(window);
        let steps = extra.div_ceil(window - window / 4);
        (0..=steps)
            .map(|i| (extra * i).checked_div(steps).unwrap_or(0))
            .collect()
    };
    let columns = starts(width, INPUT_WIDTH);
    starts(height, INPUT_HEIGHT)
        .into_iter()
        .flat_map(|y| columns.iter().map(move |&x| (x, y)))
        .collect()
}

fn is_plain(window: &SubImage<&RgbaImage>) -> bool {
    let (mut darkest, mut lightest) = ([u8::MAX; 3], [0; 3]);
    for (_, _, pixel) in window.pixels() {
        for channel in 0..3 {
            darkest[channel] = darkest[channel].min(pixel[channel]);
            lightest[channel] = lightest[channel].max(pixel[channel]);
        }
    }
    (0..3).all(|channel| lightest[channel] - darkest[channel] < PLAIN_RANGE)
}

pub struct Faces {
    model: Model,
}

impl Faces {
    pub fn load(dir: &Path) -> FaceResult<Self> {
        let model = Model::load_file(dir.join(MODEL))
            .map_err(|err| FaceError::Model(format!("{MODEL}: {err}")))?;
        Ok(Self { model })
    }

    pub fn detect(&self, image: &RgbaImage) -> FaceResult<Vec<Rect>> {
        let size = image.dimensions();
        if size.0 == 0 || size.1 == 0 {
            return Ok(Vec::new());
        }
        let levels: Vec<RgbaImage> = scales(size)
            .into_par_iter()
            .map(|scale| {
                let [width, height] =
                    [size.0, size.1].map(|side| ((side as f32 / scale).round() as u32).max(1));
                image::imageops::resize(image, width, height, FilterType::Triangle)
            })
            .collect();
        let mut looks: Vec<(&RgbaImage, (u32, u32))> = levels
            .iter()
            .flat_map(|level| {
                windows(level.dimensions())
                    .into_iter()
                    .map(move |at| (level, at))
            })
            .collect();
        let whole;
        if fits_whole(size) {
            whole = image::imageops::resize(image, INPUT_WIDTH, INPUT_HEIGHT, FilterType::Triangle);
            looks.push((&whole, (0, 0)));
        }
        let detections = self.look(&looks)?;
        Ok(suppress(detections)
            .into_iter()
            .map(|detection| detection.to_rect(size))
            .filter(|rect| rect.width > 0 && rect.height > 0)
            .filter(|rect| rect.width as f32 <= MAX_FACE_RATIO * rect.height as f32)
            .collect())
    }

    fn look(&self, looks: &[(&RgbaImage, (u32, u32))]) -> FaceResult<Vec<Detection>> {
        let next = AtomicUsize::new(0);
        let work = || {
            let pool = Arc::new(rten::ThreadPool::with_num_threads(1));
            let options = RunOptions::default().with_thread_pool(Some(pool));
            let mut found = Vec::new();
            while let Some(&(level, (x, y))) = looks.get(next.fetch_add(1, Ordering::Relaxed)) {
                let window = image::imageops::crop_imm(level, x, y, INPUT_WIDTH, INPUT_HEIGHT);
                if is_plain(&window) {
                    continue;
                }
                let mut input = RgbaImage::new(INPUT_WIDTH, INPUT_HEIGHT);
                image::imageops::replace(&mut input, &*window, 0, 0);
                found.extend(
                    self.run(&input, &options)?
                        .into_iter()
                        .filter(|detection| detection.score >= MIN_SCORE)
                        .filter_map(|found| found.in_window((x, y), level.dimensions())),
                );
            }
            Ok(found)
        };
        let cores = thread::available_parallelism().map_or(1, usize::from);
        let crew = cores.min(MAX_CREW).min(looks.len());
        let found: FaceResult<Vec<Vec<Detection>>> = thread::scope(|scope| {
            let crew: Vec<_> = (0..crew).map(|_| scope.spawn(work)).collect();
            crew.into_iter()
                .map(|worker| {
                    worker
                        .join()
                        .unwrap_or_else(|_| Err(FaceError::Engine("a thread stopped".into())))
                })
                .collect()
        });
        Ok(found?.concat())
    }

    fn run(&self, image: &RgbaImage, options: &RunOptions) -> FaceResult<Vec<Detection>> {
        let mut input =
            NdTensor::<f32, 4>::zeros([1, 3, INPUT_HEIGHT as usize, INPUT_WIDTH as usize]);
        for (x, y, pixel) in image.enumerate_pixels() {
            for channel in 0..3 {
                input[[0, channel, y as usize, x as usize]] =
                    (f32::from(pixel[channel]) - 127.) / 128.;
            }
        }

        let node = |name: &str| {
            self.model
                .node_id(name)
                .map_err(|err| FaceError::Model(format!("{MODEL}: {err}")))
        };
        let [scores, locations] = self
            .model
            .run_n(
                vec![(node(INPUT_NODE)?, input.into())],
                [node(SCORES_NODE)?, node(LOCATIONS_NODE)?],
                Some(options.clone()),
            )
            .map_err(|err| FaceError::Engine(err.to_string()))?;
        let scores: NdTensor<f32, 3> = scores
            .try_into()
            .map_err(|_| FaceError::Engine("unexpected scores output".into()))?;
        let locations: NdTensor<f32, 3> = locations
            .try_into()
            .map_err(|_| FaceError::Engine("unexpected box output".into()))?;
        let priors = priors();
        if scores.size(1) != priors.len()
            || locations.size(1) != priors.len()
            || scores.size(2) < 2
            || locations.size(2) < 4
        {
            return Err(FaceError::Engine("unexpected output shape".into()));
        }
        Ok(priors
            .iter()
            .enumerate()
            .map(|(i, prior)| {
                let offsets = [0, 1, 2, 3].map(|k| locations[[0, i, k]]);
                decode(offsets, *prior, scores[[0, i, 1]])
            })
            .collect())
    }
}

pub struct FaceState {
    models: PathBuf,
    engine: Mutex<Option<Arc<Faces>>>,
}

impl FaceState {
    pub fn new(models: PathBuf) -> Self {
        Self {
            models,
            engine: Mutex::new(None),
        }
    }
}

pub fn detect_now(app: &AppHandle, image: &RgbaImage) -> FaceResult<Vec<Rect>> {
    let state = app.state::<FaceState>();
    let engine = {
        let mut slot = state
            .engine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match slot.as_ref() {
            Some(engine) => Arc::clone(engine),
            None => {
                let engine = Arc::new(Faces::load(&state.models)?);
                *slot = Some(Arc::clone(&engine));
                engine
            }
        }
    };
    engine.detect(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::OnceLock};

    fn bundled_models_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(MODELS_DIR)
    }

    fn engine() -> &'static Faces {
        static ENGINE: OnceLock<Faces> = OnceLock::new();
        ENGINE.get_or_init(|| Faces::load(&bundled_models_dir()).expect("load the face model"))
    }

    fn portrait() -> RgbaImage {
        image::open(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("face-portrait.jpg"),
        )
        .unwrap()
        .into_rgba8()
    }

    const MODEL_SHA256: &str = "dc64d1dcc24c426d15a88e27091add475fc201763f866792f3ad09ebaeb0d1dc";

    #[test]
    fn models_dir_defaults_to_the_resource_dir() {
        if std::env::var_os(MODELS_DIR_ENV).is_none() {
            assert_eq!(
                models_dir(Path::new("/resources")),
                Path::new("/resources").join(MODELS_DIR)
            );
        }
    }

    #[test]
    fn the_bundled_model_matches_its_checksum() {
        use sha2::{Digest, Sha256};
        let bytes = fs::read(bundled_models_dir().join(MODEL)).unwrap();
        let actual: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(actual, MODEL_SHA256);
        let licence = fs::read_to_string(bundled_models_dir().join("LICENSE.md")).unwrap();
        assert!(
            licence.contains(MODEL_SHA256),
            "LICENSE.md lists the checksum"
        );
    }

    #[test]
    fn the_bundle_ships_the_model_and_its_licence() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let resources = &config["bundle"]["resources"];
        for file in [MODEL, "LICENSE.md"] {
            let path = format!("{MODELS_DIR}/{file}");
            assert_eq!(resources[&path], path.as_str(), "bundle.resources");
        }
    }

    #[test]
    fn a_missing_model_is_a_model_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let err = Faces::load(dir.path()).err().expect("no model to load");
        assert!(matches!(err, FaceError::Model(_)), "got {err:?}");
        assert!(err.to_string().contains(MODEL), "{err}");
    }

    #[test]
    fn a_blank_image_has_no_faces() {
        let blank = RgbaImage::from_pixel(640, 480, image::Rgba([255, 255, 255, 255]));
        assert_eq!(engine().detect(&blank).unwrap(), vec![]);
        assert_eq!(engine().detect(&RgbaImage::new(0, 0)).unwrap(), vec![]);
    }

    #[test]
    fn the_portrait_has_one_face_in_its_upper_half() {
        let image = portrait();
        let (width, height) = image.dimensions();
        let faces = engine().detect(&image).unwrap();
        assert_eq!(faces.len(), 1, "{faces:?}");
        let face = faces[0];
        assert!(
            face.width > width / 8 && face.height > height / 10,
            "{face:?}"
        );
        assert!(face.x >= 0 && face.y >= 0, "{face:?}");
        assert!(face.x.unsigned_abs() + face.width <= width, "{face:?}");
        assert!(face.y.unsigned_abs() + face.height <= height, "{face:?}");
        let centre_y = face.y.unsigned_abs() + face.height / 2;
        assert!(centre_y < height * 2 / 3, "{face:?}");
    }

    fn page_with_heads((width, height): (u32, u32), side: u32, spots: &[(u32, u32)]) -> RgbaImage {
        let head = image::imageops::crop_imm(&portrait(), 137, 50, 120, 120).to_image();
        let small = image::imageops::resize(&head, side, side, FilterType::Triangle);
        let mut page = RgbaImage::from_pixel(width, height, image::Rgba([245, 245, 247, 255]));
        for &(x, y) in spots {
            image::imageops::replace(&mut page, &small, i64::from(x), i64::from(y));
        }
        page
    }

    fn assert_heads_found(size: (u32, u32), side: u32, spots: &[(u32, u32)]) {
        let found = engine()
            .detect(&page_with_heads(size, side, spots))
            .unwrap();
        assert_eq!(found.len(), spots.len(), "{size:?} {side} px: {found:?}");
        for &(x, y) in spots {
            assert!(
                found.iter().any(|face| {
                    let centre = (
                        face.x.unsigned_abs() + face.width / 2,
                        face.y.unsigned_abs() + face.height / 2,
                    );
                    (x..x + side).contains(&centre.0) && (y..y + side).contains(&centre.1)
                }),
                "{size:?} {side} px at {x},{y}: {found:?}"
            );
        }
    }

    #[test]
    fn small_profile_pictures_have_faces() {
        let list: Vec<(u32, u32)> = (0..12).map(|row| (1400, 35 + row * 150)).collect();
        assert_heads_found((2880, 1800), 80, &list);
        let list: Vec<(u32, u32)> = (0..12).map(|row| (700, 17 + row * 75)).collect();
        assert_heads_found((1440, 900), 40, &list);
    }

    #[test]
    fn scrolling_captures_have_faces() {
        let article: Vec<(u32, u32)> = (0..4).map(|row| (760, 760 + row * 2000)).collect();
        assert_heads_found((2000, 8000), 480, &article);
        assert_heads_found((1200, 9000), 96, &[(40, 3000), (900, 8800)]);
    }

    #[test]
    fn a_long_capture_is_searched_to_its_end() {
        let spots = [(300, 700), (900, 11_000), (40, 19_800)];
        assert_heads_found((1200, 20_000), 96, &spots);
    }

    #[test]
    fn only_a_window_of_one_colour_is_plain() {
        let mut page = RgbaImage::from_pixel(400, 300, image::Rgba([245, 246, 248, 255]));
        let plain = |page: &RgbaImage| {
            is_plain(&image::imageops::crop_imm(
                page,
                40,
                30,
                INPUT_WIDTH,
                INPUT_HEIGHT,
            ))
        };
        page.put_pixel(200, 100, image::Rgba([238, 246, 248, 255]));
        assert!(plain(&page));
        page.put_pixel(39, 100, image::Rgba([0, 0, 0, 255]));
        assert!(plain(&page));
        page.put_pixel(200, 100, image::Rgba([245, 200, 248, 255]));
        assert!(!plain(&page));
    }

    #[test]
    fn windows_cover_the_picture_and_overlap() {
        assert_eq!(windows((320, 240)), vec![(0, 0)]);
        assert_eq!(windows((100, 60)), vec![(0, 0)]);
        assert_eq!(
            windows((640, 400)),
            vec![(0, 0), (160, 0), (320, 0), (0, 160), (160, 160), (320, 160)]
        );
    }

    #[test]
    fn a_box_cut_by_a_window_is_left_to_the_next_one() {
        let cut = detection(0.9, 0.4, 1., 0.6, 0.9);
        assert_eq!(cut.in_window((0, 0), (640, 240)), None);
        let at_the_edge = cut.in_window((320, 0), (640, 240)).unwrap();
        assert!((at_the_edge.x1 - 0.95).abs() < 1e-5, "{at_the_edge:?}");
        assert!((at_the_edge.x2 - 1.).abs() < 1e-5, "{at_the_edge:?}");
        assert!((at_the_edge.y1 - 0.4).abs() < 1e-5, "{at_the_edge:?}");
    }

    #[test]
    fn a_box_inside_a_larger_one_is_dropped() {
        let face = detection(0.1, 0.1, 0.5, 0.5, 0.8);
        let part = detection(0.2, 0.2, 0.3, 0.3, 0.95);
        assert_eq!(suppress(vec![part, face]), vec![face]);
    }

    fn detection(x1: f32, y1: f32, x2: f32, y2: f32, score: f32) -> Detection {
        Detection {
            x1,
            y1,
            x2,
            y2,
            score,
        }
    }

    #[test]
    fn low_scores_and_overlaps_are_dropped() {
        let best = detection(0.1, 0.1, 0.3, 0.3, 0.95);
        let overlapping = detection(0.12, 0.12, 0.32, 0.32, 0.9);
        let apart = detection(0.6, 0.6, 0.8, 0.8, 0.8);
        let weak = detection(0.4, 0.0, 0.5, 0.1, 0.5);
        assert_eq!(
            suppress(vec![apart, weak, overlapping, best]),
            vec![best, apart]
        );
    }

    #[test]
    fn there_is_a_prior_for_every_box_the_model_outputs() {
        let priors = priors();
        assert_eq!(priors.len(), 4420);
        assert_eq!(priors[0], [0.0125, 1. / 60., 10. / 320., 10. / 240.]);
        assert_eq!(priors[2][2], 24. / 320.);
        assert_eq!(priors[4419][3], 1.);
    }

    #[test]
    fn zero_offsets_decode_to_the_prior() {
        let decoded = decode([0.; 4], [0.5, 0.5, 0.2, 0.4], 0.9);
        assert_eq!(decoded, detection(0.4, 0.3, 0.6, 0.7, 0.9));
    }

    #[test]
    fn boxes_scale_to_capture_pixels() {
        let rect = detection(0.25, 0.5, 0.5, 1.2, 0.9).to_rect((800, 600));
        assert_eq!(
            rect,
            Rect {
                x: 200,
                y: 300,
                width: 200,
                height: 300,
            }
        );
    }
}
