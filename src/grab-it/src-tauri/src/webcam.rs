use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tauri::{
    Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
    webview::{PermissionKind, PermissionResponse},
};

use crate::rt::AppHandle;
use crate::windows::E2eBrowserArgs;
use crate::{
    capture::Rect,
    screen::MonitorInfo,
    segmentation,
    settings::{RecordingSettings, WebcamBackground, WebcamShape},
};

pub const LABEL: &str = "webcam";
const CAMERAS_FILE: &str = "cameras.json";
const SIZE: f64 = 200.0;
const MAX_SHARE: f64 = 0.4;
const MIN_SIZE: f64 = 72.0;
const MARGIN: f64 = 24.0;
const SHADOW_ROOM: f64 = 24.0;

fn proportions(shape: WebcamShape) -> (f64, f64) {
    match shape {
        WebcamShape::Squircle | WebcamShape::Round | WebcamShape::Blob => (1.0, 1.0),
        WebcamShape::Arch => (0.88, 1.10),
        WebcamShape::Pill => (0.84, 1.20),
        WebcamShape::Wide => (1.28, 0.80),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct Camera {
    pub id: String,
    pub name: String,
}

fn cameras_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(CAMERAS_FILE))
}

fn read_cameras(path: &Path) -> Vec<Camera> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_cameras(path: &Path, cameras: &[Camera]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(cameras).map_err(|err| err.to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    fs::write(path, json).map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn known_cameras(app: AppHandle) -> Vec<Camera> {
    cameras_path(&app)
        .map(|path| read_cameras(&path))
        .unwrap_or_default()
}

#[tauri::command]
#[specta::specta]
pub fn remember_cameras(app: AppHandle, cameras: Vec<Camera>) -> Result<(), String> {
    let path =
        cameras_path(&app).ok_or("Grab-it has no data folder to remember the cameras in.")?;
    write_cameras(&path, &cameras)
}

pub fn allow_camera<'a, R: Runtime, M: Manager<R>>(
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    builder.on_permission_request(|_, kind| match kind {
        PermissionKind::Camera => PermissionResponse::Allow,
        _ => PermissionResponse::Default,
    })
}

pub fn enable_media_streams<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    #[cfg(target_os = "linux")]
    window.with_webview(|webview| {
        use webkit2gtk::{SettingsExt, WebViewExt};
        let view = webview.inner();
        let Some(settings) = WebViewExt::settings(&view) else {
            return;
        };
        if !settings.enables_media_stream() {
            settings.set_enable_media_stream(true);
            view.reload();
        }
    })?;
    #[cfg(not(target_os = "linux"))]
    let _ = window;
    Ok(())
}

pub fn open(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    recording: &RecordingSettings,
) {
    if let Err(err) = try_open(app, monitor, image_size, rect, recording) {
        eprintln!("Grab-it: could not show the webcam: {err}");
    }
}

fn try_open(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    recording: &RecordingSettings,
) -> tauri::Result<()> {
    close(app);
    let placements = app.available_monitors().unwrap_or_default();
    let (origin, size) = crate::overlay::placement_for(monitor, &placements);
    let (area_origin, area_size) = screen_area(
        rect,
        image_size,
        (origin.x, origin.y),
        (size.width, size.height),
    );
    let (bubble, bubble_size) = place(
        area_origin,
        area_size,
        monitor.scale_factor,
        recording.webcam_shape,
    );
    let (position, size) = with_shadow_room(bubble, bubble_size, monitor.scale_factor);

    #[cfg(target_os = "linux")]
    let strips = std::sync::Mutex::new(Some(bubble_strips(
        recording.webcam_shape,
        (
            logical(bubble_size.width, monitor.scale_factor) as i32,
            logical(bubble_size.height, monitor.scale_factor) as i32,
        ),
    )));
    let builder =
        WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(page_url(recording).into()))
            .e2e_browser_args()
            .title("Grab-it webcam")
            .inner_size(
                logical(size.width, monitor.scale_factor),
                logical(size.height, monitor.scale_factor),
            )
            .decorations(false)
            .transparent(true)
            .resizable(cfg!(target_os = "linux"))
            .min_inner_size(1.0, 1.0)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible_on_all_workspaces(true)
            .focused(false)
            .shadow(false)
            .visible(false)
            .on_page_load(move |window, payload| {
                #[cfg(target_os = "linux")]
                {
                    let mut strips = strips
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if payload.event() == tauri::webview::PageLoadEvent::Finished {
                        if let Some(strips) = strips.take() {
                            crate::compositor::cut_while_absent(&window, strips);
                        }
                    } else if strips.is_some() && !crate::compositor::is_running() {
                        crate::compositor::cut(&window, &[]);
                    }
                }
                #[cfg(not(target_os = "linux"))]
                let _ = (window, payload);
            });
    let window = allow_camera(builder).build()?;
    enable_media_streams(&window)?;
    crate::overlay::place_window(&window, position, size, monitor.scale_factor)?;
    crate::windows::show_without_focus(&window)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn bubble_strips(shape: WebcamShape, (width, height): (i32, i32)) -> Vec<crate::compositor::Strip> {
    let (top, bottom) = match shape {
        WebcamShape::Squircle => ((0.26, 0.26), (0.26, 0.26)),
        WebcamShape::Round => ((0.5, 0.5), (0.5, 0.5)),
        WebcamShape::Arch => ((0.5, 0.4), (0.17, 0.14)),
        WebcamShape::Pill => ((0.5, 0.35), (0.5, 0.35)),
        WebcamShape::Wide => ((0.14, 0.22), (0.14, 0.22)),
        WebcamShape::Blob => ((0.5, 0.5), (0.5, 0.5)),
    };
    let edge = if shape == WebcamShape::Blob {
        width / 20
    } else {
        0
    };
    let (width, height) = (width - 2 * edge, height - 2 * edge);
    let (across, down) = (f64::from(width), f64::from(height));
    let inset = |from_edge: f64, (x, y): (f64, f64)| {
        let into = (1.0 - from_edge / (y * down)).max(0.0);
        x * across * (1.0 - (1.0 - into * into).max(0.0).sqrt())
    };
    let room = SHADOW_ROOM as i32 + edge;
    (0..height)
        .map(|row| {
            let middle = f64::from(row) + 0.5;
            let inset = inset(middle, top).max(inset(down - middle, bottom)).ceil() as i32;
            (room + inset, room + row, width - 2 * inset, 1)
        })
        .filter(|strip| strip.2 > 0)
        .collect()
}

fn logical(length: u32, scale: f64) -> f64 {
    f64::from(length) / sane_scale(scale)
}

fn sane_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

#[tauri::command(async)]
pub fn webcam_segment(
    request: tauri::ipc::Request<'_>,
    app: AppHandle,
) -> Result<tauri::ipc::Response, String> {
    let tauri::ipc::InvokeBody::Raw(frame) = request.body() else {
        return Err("expected the frame's bytes".to_owned());
    };
    segmentation::segment_now(&app, frame)
        .map(tauri::ipc::Response::new)
        .map_err(|err| err.to_string())
}

pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL)
        && let Err(err) = window.destroy()
    {
        eprintln!("Grab-it: could not close the webcam: {err}");
    }
}

fn page_url(recording: &RecordingSettings) -> String {
    let mut url = format!(
        "index.html#/webcam?shape={}",
        recording.webcam_shape.as_str()
    );
    if !recording.mirror_webcam {
        url.push_str("&mirror=0");
    }
    if let Some(camera) = &recording.camera {
        url.push_str("&camera=");
        url.push_str(&encode_component(camera));
    }
    let background = recording.webcam_background;
    if background != WebcamBackground::None {
        url.push_str("&background=");
        url.push_str(background.as_str());
    }
    match background {
        WebcamBackground::None => {}
        WebcamBackground::Blur => {
            url.push_str(&format!("&blur={}", recording.webcam_blur));
        }
        WebcamBackground::Color => {
            let color = recording.webcam_background_color.trim_start_matches('#');
            url.push_str("&color=");
            url.push_str(&encode_component(color));
        }
    }
    url
}

fn encode_component(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

pub fn screen_area(
    rect: Rect,
    image_size: (u32, u32),
    monitor_origin: (i32, i32),
    monitor_size: (u32, u32),
) -> ((i32, i32), (u32, u32)) {
    let ratio = |screen: u32, image: u32| {
        if image == 0 {
            1.0
        } else {
            f64::from(screen) / f64::from(image)
        }
    };
    let (sx, sy) = (
        ratio(monitor_size.0, image_size.0),
        ratio(monitor_size.1, image_size.1),
    );
    (
        (
            monitor_origin.0 + (f64::from(rect.x) * sx).round() as i32,
            monitor_origin.1 + (f64::from(rect.y) * sy).round() as i32,
        ),
        (
            (f64::from(rect.width) * sx).round() as u32,
            (f64::from(rect.height) * sy).round() as u32,
        ),
    )
}

pub fn place(
    origin: (i32, i32),
    size: (u32, u32),
    scale: f64,
    shape: WebcamShape,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let scale = sane_scale(scale);
    let (area_width, area_height) = (f64::from(size.0), f64::from(size.1));
    let shorter = area_width.min(area_height);
    let side = (SIZE * scale)
        .min(shorter * MAX_SHARE)
        .max((MIN_SIZE * scale).min(shorter));
    let (share_x, share_y) = proportions(shape);
    let fit = (area_width / (side * share_x))
        .min(area_height / (side * share_y))
        .min(1.0);
    let width = (side * share_x * fit).round().max(1.0);
    let height = (side * share_y * fit).round().max(1.0);
    let margin = (MARGIN * scale)
        .min(((area_width - width) / 2.0).max(0.0))
        .min(((area_height - height) / 2.0).max(0.0))
        .round();
    let x = f64::from(origin.0) + area_width - width - margin;
    let y = f64::from(origin.1) + area_height - height - margin;
    (
        PhysicalPosition::new(
            (x.round() as i32).max(origin.0),
            (y.round() as i32).max(origin.1),
        ),
        PhysicalSize::new(width as u32, height as u32),
    )
}

pub fn with_shadow_room(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    scale: f64,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let room = (SHADOW_ROOM * sane_scale(scale)).round() as u32;
    (
        PhysicalPosition::new(position.x - room as i32, position.y - room as i32),
        PhysicalSize::new(size.width + 2 * room, size.height + 2 * room),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place_round(
        origin: (i32, i32),
        size: (u32, u32),
        scale: f64,
    ) -> (PhysicalPosition<i32>, u32) {
        let (position, bubble) = place(origin, size, scale, WebcamShape::Round);
        assert_eq!(bubble.width, bubble.height);
        (position, bubble.width)
    }

    #[test]
    fn without_a_compositor_the_bubble_is_cut_to_its_shape() {
        let round = bubble_strips(WebcamShape::Round, (200, 200));
        let covered = |strips: &[crate::compositor::Strip], x: i32, y: i32| {
            strips
                .iter()
                .any(|&(left, top, width, _)| top == y && (left..left + width).contains(&x))
        };
        assert!(covered(&round, 124, 124) && covered(&round, 26, 124));
        assert!(!covered(&round, 30, 30) && !covered(&round, 10, 124));
        let arch = bubble_strips(WebcamShape::Arch, (176, 220));
        assert!(!covered(&arch, 30, 30) && covered(&arch, 40, 235));
        for shape in [
            WebcamShape::Squircle,
            WebcamShape::Pill,
            WebcamShape::Wide,
            WebcamShape::Blob,
        ] {
            let strips = bubble_strips(shape, (200, 160));
            assert!(covered(&strips, 124, 104), "{shape:?}");
            assert!(!covered(&strips, 25, 25), "{shape:?}");
            assert!(
                strips
                    .iter()
                    .all(|strip| strip.0 >= 24 && strip.0 + strip.2 <= 224)
            );
        }
    }

    #[test]
    fn opens_in_the_bottom_right_corner_of_the_area() {
        let (position, side) = place_round((100, 50), (1280, 720), 1.0);
        assert_eq!(side, 200);
        assert_eq!(
            position,
            PhysicalPosition::new(100 + 1280 - 200 - 24, 50 + 720 - 200 - 24)
        );
    }

    #[test]
    fn grows_with_the_scale_factor() {
        let (position, side) = place_round((0, 0), (2560, 1440), 2.0);
        assert_eq!(side, 400);
        assert_eq!(
            position,
            PhysicalPosition::new(2560 - 400 - 48, 1440 - 400 - 48)
        );
    }

    #[test]
    fn shrinks_to_fit_a_small_area_and_stays_inside_it() {
        let (position, side) = place_round((10, 20), (500, 300), 1.0);
        assert_eq!(side, 120);
        assert_eq!(
            position,
            PhysicalPosition::new(10 + 500 - 120 - 24, 20 + 300 - 120 - 24)
        );

        let (_, side) = place_round((0, 0), (150, 150), 1.0);
        assert_eq!(side, 72);
        let (position, side) = place_round((5, 5), (60, 40), 1.0);
        assert_eq!(side, 40);
        assert_eq!(position, PhysicalPosition::new(5 + 60 - 40, 5));
    }

    #[test]
    fn takes_about_the_same_area_whatever_its_shape() {
        let area = ((100, 50), (1280, 720));
        for (shape, width, height) in [
            (WebcamShape::Squircle, 200, 200),
            (WebcamShape::Blob, 200, 200),
            (WebcamShape::Arch, 176, 220),
            (WebcamShape::Pill, 168, 240),
            (WebcamShape::Wide, 256, 160),
        ] {
            let (position, size) = place(area.0, area.1, 1.0, shape);
            assert_eq!(size, PhysicalSize::new(width, height), "{shape:?}");
            assert_eq!(
                position,
                PhysicalPosition::new(
                    100 + 1280 - width as i32 - 24,
                    50 + 720 - height as i32 - 24
                ),
                "{shape:?}"
            );
        }
    }

    #[test]
    fn a_tall_or_wide_shape_shrinks_to_fit_a_narrow_area() {
        let (position, size) = place((0, 0), (400, 80), 1.0, WebcamShape::Pill);
        assert_eq!(size, PhysicalSize::new(56, 80));
        assert_eq!(position, PhysicalPosition::new(400 - 56, 0));
        let (_, size) = place((0, 0), (80, 400), 1.0, WebcamShape::Wide);
        assert_eq!(size, PhysicalSize::new(80, 50));
    }

    #[test]
    fn leaves_room_around_the_bubble_for_its_shadow() {
        let (position, size) = with_shadow_room(
            PhysicalPosition::new(1056, 496),
            PhysicalSize::new(200, 200),
            1.0,
        );
        assert_eq!(position, PhysicalPosition::new(1032, 472));
        assert_eq!(size, PhysicalSize::new(248, 248));
        let (position, size) = with_shadow_room(
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(352, 512),
            2.0,
        );
        assert_eq!(position, PhysicalPosition::new(-48, -48));
        assert_eq!(size, PhysicalSize::new(448, 608));
    }

    #[test]
    fn is_built_at_its_side_in_logical_pixels() {
        let (_, side) = place_round((0, 0), (2560, 1440), 2.0);
        assert_eq!(logical(side, 2.0), 200.0);
        let (_, side) = place_round((460, 80), (920, 560), 1.0);
        assert_eq!(logical(side, 1.0), 200.0);
        assert_eq!(logical(150, 1.5), 100.0);
        assert_eq!(logical(200, f64::NAN), 200.0);
        assert_eq!(logical(200, 0.0), 200.0);
    }

    #[test]
    fn a_bad_scale_counts_as_one() {
        assert_eq!(
            place_round((0, 0), (1000, 1000), f64::NAN),
            place_round((0, 0), (1000, 1000), 1.0)
        );
        assert_eq!(
            place_round((0, 0), (1000, 1000), 0.0),
            place_round((0, 0), (1000, 1000), 1.0)
        );
    }

    #[test]
    fn maps_the_area_from_image_pixels_to_the_screen() {
        let rect = Rect {
            x: 200,
            y: 100,
            width: 800,
            height: 600,
        };
        assert_eq!(
            screen_area(rect, (1920, 1080), (1920, 0), (1920, 1080)),
            ((2120, 100), (800, 600))
        );
        assert_eq!(
            screen_area(rect, (2880, 1800), (0, 0), (1440, 900)),
            ((100, 50), (400, 300))
        );
        assert_eq!(
            screen_area(rect, (0, 0), (-1280, 0), (1280, 1024)),
            ((-1080, 100), (800, 600))
        );
    }

    #[test]
    fn remembers_the_cameras_listed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data").join(CAMERAS_FILE);
        assert_eq!(read_cameras(&path), Vec::new());
        let cameras = vec![
            Camera {
                id: "cam-1".into(),
                name: "FaceTime HD Camera".into(),
            },
            Camera {
                id: "cam-2".into(),
                name: "Logitech BRIO".into(),
            },
        ];
        write_cameras(&path, &cameras).unwrap();
        assert_eq!(read_cameras(&path), cameras);
        write_cameras(&path, &[]).unwrap();
        assert_eq!(read_cameras(&path), Vec::new());
    }

    #[test]
    fn an_unreadable_camera_list_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CAMERAS_FILE);
        fs::write(&path, b"{not json").unwrap();
        assert_eq!(read_cameras(&path), Vec::new());
        fs::write(&path, br#"[{"id":"cam-1"}]"#).unwrap();
        assert_eq!(read_cameras(&path), Vec::new());
    }

    #[test]
    fn the_page_is_told_the_shape_and_the_camera() {
        let recording = RecordingSettings::default();
        assert_eq!(page_url(&recording), "index.html#/webcam?shape=squircle");
        let recording = RecordingSettings {
            webcam_shape: WebcamShape::Arch,
            mirror_webcam: false,
            camera: Some("a b/c+d=é".into()),
            ..RecordingSettings::default()
        };
        assert_eq!(
            page_url(&recording),
            "index.html#/webcam?shape=arch&mirror=0&camera=a%20b%2Fc%2Bd%3D%C3%A9"
        );
    }

    #[test]
    fn the_page_is_told_the_background() {
        let blur = RecordingSettings {
            webcam_background: WebcamBackground::Blur,
            webcam_blur: 72,
            ..RecordingSettings::default()
        };
        assert_eq!(
            page_url(&blur),
            "index.html#/webcam?shape=squircle&background=blur&blur=72"
        );
        let color = RecordingSettings {
            webcam_background: WebcamBackground::Color,
            webcam_background_color: "#336699".into(),
            ..RecordingSettings::default()
        };
        assert_eq!(
            page_url(&color),
            "index.html#/webcam?shape=squircle&background=color&color=336699"
        );
        let none = RecordingSettings {
            webcam_background_color: "#336699".into(),
            webcam_blur: 10,
            ..RecordingSettings::default()
        };
        assert_eq!(page_url(&none), "index.html#/webcam?shape=squircle");
    }
}
