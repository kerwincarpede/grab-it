use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::rt::{AppHandle, WebviewWindow};

pub const MIN: (f64, f64) = (640.0, 460.0);
const FIRST: (f64, f64) = (1100.0, 760.0);
const SIZE_FILE: &str = "video-editor-window.json";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSize {
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

impl Default for EditorSize {
    fn default() -> Self {
        Self {
            width: FIRST.0,
            height: FIRST.1,
            maximized: false,
        }
    }
}

impl EditorSize {
    fn within(self, area: Option<(f64, f64)>) -> Self {
        let fit = |side: f64, first: f64, min: f64, room: Option<f64>| {
            let side = if side.is_finite() { side } else { first };
            side.min(room.unwrap_or(f64::INFINITY)).max(min)
        };
        Self {
            width: fit(self.width, FIRST.0, MIN.0, area.map(|area| area.0)),
            height: fit(self.height, FIRST.1, MIN.1, area.map(|area| area.1)),
            ..self
        }
    }

    fn closing(self, size: (f64, f64), minimized: bool, maximized: bool) -> Option<Self> {
        if minimized || size.0 <= 0.0 || size.1 <= 0.0 {
            return None;
        }
        Some(if maximized {
            Self {
                maximized: true,
                ..self
            }
        } else {
            Self {
                width: size.0,
                height: size.1,
                maximized: false,
            }
        })
    }
}

fn read(path: &Path) -> EditorSize {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write(path: &Path, size: EditorSize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(&size).map_err(|err| err.to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    fs::write(path, json).map_err(|err| err.to_string())
}

fn size_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(SIZE_FILE))
}

pub fn opening(app: &AppHandle, area: Option<(f64, f64)>) -> EditorSize {
    size_path(app)
        .map(|path| read(&path))
        .unwrap_or_default()
        .within(area)
}

pub fn remember(window: &WebviewWindow) {
    let app = window.app_handle();
    let (Some(path), Ok(size), Ok(scale)) =
        (size_path(app), window.inner_size(), window.scale_factor())
    else {
        return;
    };
    let logical = size.to_logical::<f64>(scale);
    let Some(next) = read(&path).closing(
        (logical.width.round(), logical.height.round()),
        window.is_minimized().unwrap_or(false),
        window.is_maximized().unwrap_or(false),
    ) else {
        return;
    };
    if let Err(err) = write(&path, next) {
        eprintln!("Grab-it: could not save the video editor's size: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_kept_between_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data").join(SIZE_FILE);
        assert_eq!(read(&path), EditorSize::default());
        let left = EditorSize::default()
            .closing((1500.0, 900.0), false, false)
            .unwrap();
        write(&path, left).unwrap();
        assert_eq!(read(&path), left);
        assert_eq!((left.width, left.height), (1500.0, 900.0));
    }

    #[test]
    fn a_maximized_window_keeps_the_size_it_returns_to() {
        let before = EditorSize::default()
            .closing((900.0, 700.0), false, false)
            .unwrap();
        let maximized = before.closing((2560.0, 1400.0), false, true).unwrap();
        assert_eq!((maximized.width, maximized.height), (900.0, 700.0));
        assert!(maximized.maximized);
        let restored = maximized.closing((800.0, 600.0), false, false).unwrap();
        assert!(!restored.maximized);
    }

    #[test]
    fn a_minimized_window_leaves_the_saved_size_alone() {
        let saved = EditorSize::default();
        assert_eq!(saved.closing((0.0, 0.0), true, false), None);
        assert_eq!(saved.closing((160.0, 28.0), true, false), None);
        assert_eq!(saved.closing((0.0, 600.0), false, false), None);
        assert_eq!(saved.closing((800.0, 0.0), false, true), None);
    }

    #[test]
    fn a_saved_size_fits_the_screen_and_the_smallest_window() {
        let size = |width, height| EditorSize {
            width,
            height,
            maximized: false,
        };
        let area = Some((1280.0, 700.0));
        assert_eq!(size(2000.0, 1200.0).within(area), size(1280.0, 700.0));
        assert_eq!(size(10.0, -4.0).within(area), size(MIN.0, MIN.1));
        assert_eq!(
            size(f64::NAN, f64::INFINITY).within(None),
            size(FIRST.0, FIRST.1)
        );
        assert_eq!(
            size(1000.0, 600.0).within(Some((500.0, 300.0))),
            size(MIN.0, MIN.1)
        );
    }

    #[test]
    fn a_damaged_file_opens_at_the_first_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SIZE_FILE);
        fs::write(&path, b"{ not json").unwrap();
        assert_eq!(read(&path), EditorSize::default());
        fs::write(&path, br#"{ "width": 1400 }"#).unwrap();
        assert_eq!(read(&path).width, 1400.0);
        assert_eq!(read(&path).height, FIRST.1);
    }
}
