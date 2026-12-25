use std::{
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use rten::{Model, NodeId};
use rten_tensor::{NdTensor, prelude::*};
use tauri::Manager;

use crate::rt::AppHandle;

pub const MODELS_DIR: &str = "segmentation-models";
pub const MODELS_DIR_ENV: &str = "GRAB_IT_SEGMENTATION_MODELS";
pub const MODEL: &str = "model.onnx";
const INPUT_NODE: &str = "pixel_values";
const OUTPUT_NODE: &str = "alphas";

pub const FRAME_SIZE: usize = 256;
pub const FRAME_BYTES: usize = FRAME_SIZE * FRAME_SIZE * 4;

pub const MIN_PERSON: f32 = 0.25;

pub fn mask_value(alpha: f32) -> u8 {
    let alpha = if alpha.is_nan() { 0. } else { alpha };
    let person = ((alpha - MIN_PERSON) / (1. - MIN_PERSON)).clamp(0., 1.);
    (person * 255.).round() as u8
}

#[derive(Debug, Clone)]
pub enum SegmentationError {
    Model(String),
    Engine(String),
    Frame(usize),
}

impl fmt::Display for SegmentationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(err) => write!(f, "could not load the person segmentation model: {err}"),
            Self::Engine(err) => write!(f, "person segmentation failed: {err}"),
            Self::Frame(len) => write!(
                f,
                "a webcam frame is {FRAME_SIZE}×{FRAME_SIZE} RGBA ({FRAME_BYTES} bytes), not {len} bytes"
            ),
        }
    }
}

impl std::error::Error for SegmentationError {}

pub type SegmentationResult<T> = std::result::Result<T, SegmentationError>;

pub fn models_dir(resources: &Path) -> PathBuf {
    match std::env::var_os(MODELS_DIR_ENV) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => resources.join(MODELS_DIR),
    }
}

pub struct Segmenter {
    model: Model,
    input_id: NodeId,
    output_id: NodeId,
}

impl Segmenter {
    pub fn load(dir: &Path) -> SegmentationResult<Self> {
        let model = Model::load_file(dir.join(MODEL))
            .map_err(|err| SegmentationError::Model(format!("{MODEL}: {err}")))?;
        let input_id = model
            .node_id(INPUT_NODE)
            .map_err(|err| SegmentationError::Model(format!("{MODEL}: {err}")))?;
        let output_id = model
            .node_id(OUTPUT_NODE)
            .map_err(|err| SegmentationError::Model(format!("{MODEL}: {err}")))?;
        Ok(Self {
            model,
            input_id,
            output_id,
        })
    }

    pub fn segment(&self, frame: &[u8]) -> SegmentationResult<Vec<u8>> {
        if frame.len() != FRAME_BYTES {
            return Err(SegmentationError::Frame(frame.len()));
        }
        const PLANE: usize = FRAME_SIZE * FRAME_SIZE;
        const INV_255: f32 = 1.0 / 255.0;
        let mut data = vec![0.0f32; 3 * PLANE];
        let (r_plane, rest) = data.split_at_mut(PLANE);
        let (g_plane, b_plane) = rest.split_at_mut(PLANE);
        for (i, &[r, g, b, _]) in frame.as_chunks::<4>().0.iter().enumerate() {
            r_plane[i] = f32::from(r) * INV_255;
            g_plane[i] = f32::from(g) * INV_255;
            b_plane[i] = f32::from(b) * INV_255;
        }
        let input = NdTensor::from_data([1, 3, FRAME_SIZE, FRAME_SIZE], data);

        let [alphas] = self
            .model
            .run_n(vec![(self.input_id, input.into())], [self.output_id], None)
            .map_err(|err| SegmentationError::Engine(err.to_string()))?;
        let alphas: NdTensor<f32, 4> = alphas
            .try_into()
            .map_err(|_| SegmentationError::Engine("unexpected mask output".into()))?;
        if alphas.shape() != [1, 1, FRAME_SIZE, FRAME_SIZE] {
            return Err(SegmentationError::Engine(format!(
                "unexpected mask shape {:?}",
                alphas.shape()
            )));
        }
        Ok(alphas.iter().map(|alpha| mask_value(*alpha)).collect())
    }
}

pub struct SegmentationState {
    models: PathBuf,
    engine: Mutex<Option<Result<Arc<Segmenter>, SegmentationError>>>,
}

impl SegmentationState {
    pub fn new(models: PathBuf) -> Self {
        Self {
            models,
            engine: Mutex::new(None),
        }
    }

    fn engine(&self) -> SegmentationResult<Arc<Segmenter>> {
        let mut slot = self
            .engine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot.get_or_insert_with(|| Segmenter::load(&self.models).map(Arc::new))
            .clone()
    }
}

pub fn segment_now(app: &AppHandle, frame: &[u8]) -> SegmentationResult<Vec<u8>> {
    if frame.len() != FRAME_BYTES {
        return Err(SegmentationError::Frame(frame.len()));
    }
    app.state::<SegmentationState>().engine()?.segment(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::OnceLock};

    fn bundled_models_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(MODELS_DIR)
    }

    fn engine() -> &'static Segmenter {
        static ENGINE: OnceLock<Segmenter> = OnceLock::new();
        ENGINE.get_or_init(|| {
            Segmenter::load(&bundled_models_dir()).expect("load the segmentation model")
        })
    }

    fn portrait_frame() -> Vec<u8> {
        let image = image::open(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("face-portrait.jpg"),
        )
        .unwrap()
        .into_rgba8();
        image::imageops::resize(
            &image,
            FRAME_SIZE as u32,
            FRAME_SIZE as u32,
            image::imageops::FilterType::Triangle,
        )
        .into_raw()
    }

    fn average(mask: &[u8], (left, right): (f32, f32), (top, bottom): (f32, f32)) -> f32 {
        let size = FRAME_SIZE as f32;
        let (x0, x1) = ((left * size) as usize, (right * size) as usize);
        let (y0, y1) = ((top * size) as usize, (bottom * size) as usize);
        let mut sum = 0.;
        for y in y0..y1 {
            for x in x0..x1 {
                sum += f32::from(mask[y * FRAME_SIZE + x]);
            }
        }
        sum / ((x1 - x0) * (y1 - y0)) as f32
    }

    const MODEL_SHA256: &str = "3241ac4ad8aa35bdaf33946776db29f7c283a413aa0b0dacb9483594b4531aad";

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
        assert!(
            licence.contains("Apache License"),
            "LICENSE.md is Apache-2.0"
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
    fn a_missing_model_is_a_model_error_kept_for_later_frames() {
        let dir = tempfile::TempDir::new().unwrap();
        let err = Segmenter::load(dir.path()).err().expect("no model to load");
        assert!(matches!(err, SegmentationError::Model(_)), "got {err:?}");
        assert!(err.to_string().contains(MODEL), "{err}");

        let state = SegmentationState::new(dir.path().to_owned());
        assert!(state.engine().is_err());
        fs::copy(bundled_models_dir().join(MODEL), dir.path().join(MODEL)).unwrap();
        assert!(matches!(state.engine(), Err(SegmentationError::Model(_))));
    }

    #[test]
    fn a_frame_of_the_wrong_size_is_refused() {
        for len in [0, FRAME_BYTES - 4, FRAME_BYTES + 1] {
            let err = engine().segment(&vec![0; len]).unwrap_err();
            assert!(
                matches!(err, SegmentationError::Frame(n) if n == len),
                "{err:?}"
            );
        }
    }

    #[test]
    fn faint_mask_values_are_dropped_and_confident_ones_kept() {
        assert_eq!(mask_value(-0.5), 0);
        assert_eq!(mask_value(0.), 0);
        assert_eq!(mask_value(0.05), 0);
        assert_eq!(mask_value(MIN_PERSON), 0);
        assert_eq!(mask_value(f32::NAN), 0);
        let edge = mask_value(0.625);
        assert!((120..=135).contains(&edge), "{edge}");
        assert!(mask_value(0.4) < mask_value(0.6));
        assert_eq!(mask_value(1.), 255);
        assert_eq!(mask_value(1.5), 255);
    }

    #[test]
    fn the_mask_covers_the_person_in_the_portrait() {
        let mask = engine().segment(&portrait_frame()).unwrap();
        assert_eq!(mask.len(), FRAME_SIZE * FRAME_SIZE);
        let head = average(&mask, (0.6, 0.75), (0.25, 0.45));
        assert!(head > 200., "head {head}");
        let shoulders = average(&mask, (0.6, 0.9), (0.5, 0.75));
        assert!(shoulders > 200., "shoulders {shoulders}");
        let room = average(&mask, (0., 0.4), (0., 0.4));
        assert!(room < 30., "room {room}");
        let top = average(&mask, (0., 1.), (0., 0.1));
        assert!(top < 30., "top {top}");
    }
}
