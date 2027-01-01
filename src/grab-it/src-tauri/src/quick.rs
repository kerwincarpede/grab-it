use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use image::{RgbaImage, imageops::FilterType};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

use crate::rt::{AppHandle, WebviewWindow};
use crate::windows::E2eBrowserArgs;
use crate::{
    codes::{self, Code},
    library::{self, LibraryState, ShotAnnotations},
    pin,
    settings::RecordingFormat,
    windows,
};

pub const LABEL: &str = "quick";
pub const QUICK_CHANGED_EVENT: &str = "quick-changed";

const WIDTH: f64 = 336.0;
const HEIGHT: f64 = 232.0;
const LINE: f64 = 18.0;
const LETTERS_IN_TEXT: usize = 46;
const LETTERS_IN_MESSAGE: usize = 38;
const MARGIN: f64 = 20.0;
#[cfg(any(target_os = "macos", all(target_os = "linux", not(test))))]
const CORNER_RADIUS: f64 = 12.0;
const THUMB_MAX: u32 = 672;
const NO_CAPTURE: &str = "there is no capture on the card";
const HIDE_LIMIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QuickItem {
    #[serde(rename_all = "camelCase")]
    Capture {
        path: PathBuf,
        file_name: String,
        width: u32,
        height: u32,
        copied: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Text {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        original: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tidy: Option<TextTidy>,
        #[serde(
            rename = "missesLetters",
            default,
            skip_serializing_if = "std::ops::Not::not"
        )]
        misses_letters: bool,
    },
    Code {
        codes: Vec<Code>,
        text: String,
    },
    Colour {
        hex: String,
        rgb: String,
    },
    Working {
        message: String,
    },
    Notice {
        title: String,
        message: String,
    },
    Error {
        message: String,
    },
    #[serde(rename_all = "camelCase")]
    Deleted {
        file_name: String,
    },
    #[serde(rename_all = "camelCase")]
    Recorded {
        path: PathBuf,
        file_name: String,
        duration_ms: u64,
        bytes: u64,
        format: crate::settings::RecordingFormat,
        #[serde(skip_serializing_if = "Option::is_none")]
        fallback: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum TextTidy {
    Working {
        by: String,
    },
    Done {
        by: String,
        format: String,
        language: Option<String>,
        changed: bool,
        copied: bool,
    },
    Failed {
        by: String,
        message: String,
    },
}

pub use crate::settings::PopupCorner as Corner;

fn chosen(app: &AppHandle) -> (Corner, u32) {
    app.try_state::<crate::commands::SettingsState>()
        .map(|state| {
            let appearance = crate::commands::lock(&state).get().appearance;
            (appearance.popup_corner, appearance.popup_seconds)
        })
        .unwrap_or((
            Corner::default(),
            crate::settings::Appearance::default().popup_seconds,
        ))
}

pub fn preferred_corner(app: &AppHandle) -> Corner {
    chosen(app).0
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl QuickItem {
    pub fn capture(path: &Path, size: (u32, u32), copied: bool) -> Self {
        Self::Capture {
            path: path.to_path_buf(),
            file_name: name_of(path),
            width: size.0,
            height: size.1,
            copied,
            note: None,
        }
    }

    pub fn noted(mut self, text: Option<String>) -> Self {
        if let Self::Capture { note, .. } = &mut self {
            *note = text;
        }
        self
    }

    pub fn text(text: String) -> Self {
        Self::read_text(text, None)
    }

    pub fn read_text(text: String, tidy: Option<TextTidy>) -> Self {
        Self::Text {
            misses_letters: !matches!(tidy, Some(TextTidy::Working { .. }))
                && crate::ocr::misses_letters(&text),
            text,
            original: None,
            tidy,
        }
    }

    fn deleted(path: &Path) -> Self {
        Self::Deleted {
            file_name: name_of(path),
        }
    }

    fn height(&self) -> f64 {
        let lines = |text: &str, letters: usize| {
            text.lines()
                .map(|line| line.chars().count().div_ceil(letters).max(1))
                .sum::<usize>()
                .max(1) as f64
        };
        match self {
            Self::Capture { .. } | Self::Recorded { .. } | Self::Code { .. } => HEIGHT,
            Self::Colour { .. } => 96.0,
            Self::Deleted { .. } => 76.0,
            Self::Working { message } => 56.0 + LINE * lines(message, LETTERS_IN_MESSAGE),
            Self::Notice { message, .. } | Self::Error { message } => {
                66.0 + LINE * lines(message, LETTERS_IN_MESSAGE)
            }
            Self::Text {
                text,
                original,
                tidy,
                misses_letters,
            } => {
                let copies = original.is_some()
                    || matches!(tidy, Some(TextTidy::Done { copied: false, .. }));
                let actions = if copies { 38.0 } else { 0.0 };
                let hint = if *misses_letters { 2.0 * LINE } else { 0.0 };
                104.0 + actions + hint + LINE * lines(text, LETTERS_IN_TEXT)
            }
        }
        .min(HEIGHT)
    }

    pub fn colour(rgb: [u8; 3]) -> Self {
        Self::Colour {
            hex: hex_colour(rgb),
            rgb: format!("rgb({}, {}, {})", rgb[0], rgb[1], rgb[2]),
        }
    }
}

pub fn hex_colour(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct Shown {
    pub generation: u64,
    pub item: QuickItem,
    pub seconds: u32,
}

#[derive(Default)]
pub struct QuickState {
    current: Mutex<Option<Shown>>,
    generations: AtomicU64,
    last_capture: Mutex<Option<QuickItem>>,
    deletion: Mutex<Option<Deletion>>,
    see_through: AtomicBool,
}

fn is_at(path: &Path, renamed: &Path) -> bool {
    let folder = |path: &Path| path.parent().and_then(|dir| dir.canonicalize().ok());
    path == renamed
        || (path.file_name() == renamed.file_name()
            && folder(path).is_some_and(|dir| Some(dir) == folder(renamed)))
}

impl QuickItem {
    fn follow_rename(&mut self, from: &Path, to: &Path) -> bool {
        match self {
            Self::Capture {
                path, file_name, ..
            }
            | Self::Recorded {
                path, file_name, ..
            } if is_at(path, from) => {
                *path = to.to_path_buf();
                *file_name = name_of(to);
                true
            }
            _ => false,
        }
    }
}

impl QuickState {
    fn follow_rename(&self, from: &Path, to: &Path) -> Option<Shown> {
        if let Some(item) = lock(&self.last_capture).as_mut() {
            item.follow_rename(from, to);
        }
        let mut deletion = lock(&self.deletion);
        let mut current = lock(&self.current);
        if let Some(deletion) = deletion.as_mut()
            && is_at(&deletion.path, from)
        {
            deletion.path = to.to_path_buf();
            deletion.item.follow_rename(from, to);
            let shown = current
                .as_mut()
                .filter(|shown| shown.generation == deletion.generation)?;
            shown.item = QuickItem::deleted(to);
            return Some(shown.clone());
        }
        let shown = current.as_mut()?;
        shown.item.follow_rename(from, to).then(|| shown.clone())
    }
}

pub fn follow_rename(app: &AppHandle, from: &Path, to: &Path) {
    if let Some(shown) = app.state::<QuickState>().follow_rename(from, to)
        && let Some(window) = app.get_webview_window(LABEL)
    {
        let _ = window.emit(QUICK_CHANGED_EVENT, &shown);
    }
}

fn check_there(path: &Path) -> Result<(), String> {
    if path.is_file() {
        return Ok(());
    }
    Err(format!("{} is no longer there.", name_of(path)))
}

#[cfg(test)]
impl QuickState {
    pub(crate) fn hold(&self, item: QuickItem) -> u64 {
        let generation = self.generations.fetch_add(1, Ordering::Relaxed) + 1;
        *lock(&self.current) = Some(Shown {
            generation,
            item,
            seconds: 8,
        });
        generation
    }
}

struct Deletion {
    generation: u64,
    path: PathBuf,
    item: QuickItem,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn show(app: &AppHandle, item: QuickItem) -> u64 {
    if let Some(deletion) = take_deletion(app, None) {
        let app = app.clone();
        std::thread::spawn(move || finish_deletion(&app, &deletion));
    }
    show_item(app, item)
}

fn show_item(app: &AppHandle, item: QuickItem) -> u64 {
    let corner = preferred_corner(app);
    let state = app.state::<QuickState>();
    if matches!(item, QuickItem::Capture { .. }) {
        *lock(&state.last_capture) = Some(item.clone());
    }
    let shown = Shown {
        generation: state.generations.fetch_add(1, Ordering::Relaxed) + 1,
        item,
        seconds: chosen(app).1,
    };
    *lock(&state.current) = Some(shown.clone());

    let height = shown.item.height();
    if let Some(window) = app.get_webview_window(LABEL) {
        let display = crate::steps_bar::pointer_display(app);
        let _ = place(&window, display.clone(), height, corner);
        let _ = window.emit(QUICK_CHANGED_EVENT, &shown);
        let _ = windows::show_without_focus(&window);
        #[cfg(target_os = "linux")]
        let _ = place(&window, display, height, corner);
        return shown.generation;
    }
    if let Err(err) = create_window(app, height, corner) {
        eprintln!("Grab-it: could not show Quick Access: {err}");
    }
    shown.generation
}

pub fn replace(app: &AppHandle, generation: u64, item: QuickItem) -> Option<u64> {
    let window = app.get_webview_window(LABEL);
    let height = item.height();
    let state = app.state::<QuickState>();
    let mut current = lock(&state.current);
    if current.as_ref().map(|shown| shown.generation) != Some(generation) {
        return None;
    }
    let shown = Shown {
        generation: state.generations.fetch_add(1, Ordering::Relaxed) + 1,
        item,
        seconds: chosen(app).1,
    };
    *current = Some(shown.clone());
    if let Some(window) = &window {
        let _ = window.emit(QUICK_CHANGED_EVENT, &shown);
    }
    drop(current);
    if let Some(window) = &window {
        let display = window
            .current_monitor()
            .ok()
            .flatten()
            .map(|monitor| crate::record_bar::display_of(&monitor));
        let _ = place(window, display, height, preferred_corner(app));
    }
    Some(shown.generation)
}

pub fn remember(app: &AppHandle, item: QuickItem) {
    *lock(&app.state::<QuickState>().last_capture) = Some(item);
}

pub fn show_last(app: &AppHandle) -> bool {
    settle_deletion(app);
    let remembered = lock(&app.state::<QuickState>().last_capture).clone();
    let Some(item) = last_item(remembered, app.try_state::<LibraryState>().as_deref()) else {
        return false;
    };
    show(app, item);
    true
}

fn last_item(remembered: Option<QuickItem>, library: Option<&LibraryState>) -> Option<QuickItem> {
    let path = match remembered {
        Some(QuickItem::Capture { path, .. }) if path.is_file() => path,
        _ => library?.newest_image().unwrap_or_else(|err| {
            eprintln!("Grab-it: could not look up the last capture: {err}");
            None
        })?,
    };
    let size = crate::picture::dimensions(&path).unwrap_or_default();
    Some(QuickItem::capture(&path, size, false))
}

pub(crate) fn dismiss(app: &AppHandle, generation: u64) {
    {
        let state = app.state::<QuickState>();
        let mut current = lock(&state.current);
        match current.as_ref() {
            Some(shown) if shown.generation == generation => *current = None,
            _ => return,
        }
    }
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = windows::hide_unfocused(&window);
    }
    if let Some(deletion) = take_deletion(app, Some(generation)) {
        finish_deletion(app, &deletion);
    }
}

fn delete(app: &AppHandle, shown: Shown, path: &Path) -> Result<(), String> {
    crate::library::refuse_while_exporting(app, path)?;
    crate::library::save_and_close_editor(app, path);
    let state = app.state::<QuickState>();
    if matches!(shown.item, QuickItem::Capture { .. }) {
        *lock(&state.last_capture) = None;
    }
    let mut deletion = lock(&state.deletion);
    let Some(generation) = replace(app, shown.generation, QuickItem::deleted(path)) else {
        return Ok(());
    };
    *deletion = Some(Deletion {
        generation,
        path: path.to_path_buf(),
        item: shown.item,
    });
    Ok(())
}

fn undo_delete(app: &AppHandle, generation: u64) {
    let Some(deletion) = take_deletion(app, Some(generation)) else {
        return;
    };
    if matches!(deletion.item, QuickItem::Capture { .. }) {
        remember(app, deletion.item.clone());
    }
    replace(app, generation, deletion.item);
}

fn take_deletion(app: &AppHandle, generation: Option<u64>) -> Option<Deletion> {
    lock(&app.state::<QuickState>().deletion)
        .take_if(|deletion| generation.is_none_or(|generation| deletion.generation == generation))
}

pub fn settle_deletion(app: &AppHandle) {
    if let Some(deletion) = take_deletion(app, None) {
        finish_deletion(app, &deletion);
    }
}

fn finish_deletion(app: &AppHandle, deletion: &Deletion) {
    let Err(err) = crate::library::move_to_trash(app, &deletion.path) else {
        return;
    };
    let message = format!("Could not move it to the Trash: {err}");
    if lock(&app.state::<QuickState>().current).is_none() {
        show(app, QuickItem::Error { message });
    } else {
        eprintln!("Grab-it: {message}");
    }
}

pub fn hide_for_capture(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let visible = || window.is_visible().unwrap_or(false);
    if !visible() || windows::hide_unfocused(&window).is_err() {
        return;
    }
    let deadline = Instant::now() + HIDE_LIMIT;
    while visible() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(crate::overlay::OFF_SCREEN_WAIT);
}

fn create_window(app: &AppHandle, height: f64, corner: Corner) -> tauri::Result<()> {
    let see_through = cfg!(target_os = "linux") && crate::compositor::is_running();
    app.state::<QuickState>()
        .see_through
        .store(see_through, Ordering::SeqCst);
    let url = if see_through {
        "index.html#/quick?clear=1"
    } else {
        "index.html#/quick"
    };
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(url.into()));
    #[cfg(target_os = "linux")]
    let builder = builder.transparent(see_through);
    let window = builder
        .e2e_browser_args()
        .title("Grab-it Quick Access")
        .inner_size(WIDTH, height)
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .focused(false)
        .accept_first_mouse(true)
        .shadow(true)
        .visible(false)
        .build()?;
    #[cfg(target_os = "macos")]
    windows::round_corners(&window, CORNER_RADIUS)?;
    let display = crate::steps_bar::pointer_display(app);
    place(&window, display, height, corner)?;
    windows::show_without_focus(&window)
}

fn resize(window: &WebviewWindow, height: f64) -> tauri::Result<()> {
    #[cfg(all(target_os = "linux", not(test)))]
    {
        let target = window.clone();
        window.run_on_main_thread(move || {
            if let Ok(window) = target.gtk_window() {
                gtk::prelude::WidgetExt::set_size_request(&window, WIDTH as i32, height as i32);
            }
            let blended = target
                .state::<QuickState>()
                .see_through
                .load(Ordering::SeqCst)
                && crate::compositor::is_running();
            if !blended {
                let card = (0, 0, WIDTH as i32, height as i32);
                let corners = crate::compositor::rounded(card, CORNER_RADIUS as i32);
                crate::compositor::cut(&target, &corners);
            }
        })
    }
    #[cfg(not(all(target_os = "linux", not(test))))]
    window.set_size(tauri::LogicalSize::new(WIDTH, height))
}

fn place(
    window: &WebviewWindow,
    display: Option<crate::record_bar::Display>,
    height: f64,
    corner: Corner,
) -> tauri::Result<()> {
    resize(window, height)?;
    let Some(display) = display else {
        return Ok(());
    };
    let position = place_in_corner(
        (display.work.x, display.work.y),
        (display.work.width, display.work.height),
        display.scale,
        height,
        corner,
    );
    #[cfg(target_os = "macos")]
    let (position, _) =
        crate::overlay::logical_frame(position, tauri::PhysicalSize::default(), display.scale);
    window.set_position(position)
}

pub fn place_in_corner(
    origin: (i32, i32),
    size: (u32, u32),
    scale: f64,
    height: f64,
    corner: Corner,
) -> PhysicalPosition<i32> {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let margin = (MARGIN * scale).round() as i32;
    let width = (WIDTH * scale).round() as i32;
    let height = (height * scale).round() as i32;
    let left = origin.0 + margin;
    let right = origin.0 + size.0 as i32 - width - margin;
    let top = origin.1 + margin;
    let bottom = (origin.1 + size.1 as i32 - height - margin).max(origin.1);
    match corner {
        Corner::BottomLeft => PhysicalPosition::new(left, bottom),
        Corner::BottomRight => PhysicalPosition::new(right.max(origin.0), bottom),
        Corner::TopLeft => PhysicalPosition::new(left, top),
        Corner::TopRight => PhysicalPosition::new(right.max(origin.0), top),
    }
}

#[tauri::command]
#[specta::specta]
pub fn quick_info(state: State<'_, QuickState>) -> Option<Shown> {
    lock(&state.current).clone()
}

#[tauri::command]
#[specta::specta]
pub fn quick_hovered(app: AppHandle) -> bool {
    #[cfg(target_os = "linux")]
    if !crate::portal::is_wayland()
        && let Some(window) = app.get_webview_window(LABEL)
        && let (Ok(pointer), Ok(position), Ok(size)) = (
            app.cursor_position(),
            window.outer_position(),
            window.inner_size(),
        )
    {
        return is_over((pointer.x, pointer.y), position.into(), size.into());
    }
    let _ = app;
    true
}

#[cfg(any(target_os = "linux", test))]
fn is_over(pointer: (f64, f64), position: (i32, i32), size: (u32, u32)) -> bool {
    let within = |at: f64, start: i32, length: u32| {
        at >= f64::from(start) && at < f64::from(start) + f64::from(length)
    };
    within(pointer.0, position.0, size.0) && within(pointer.1, position.1, size.1)
}

#[tauri::command(async)]
pub fn quick_thumbnail(
    app: AppHandle,
    state: State<'_, QuickState>,
) -> Result<tauri::ipc::Response, String> {
    let item = match &*lock(&state.current) {
        Some(Shown { item, .. }) => item.clone(),
        None => return Err("there is nothing on the card".to_owned()),
    };
    let image = match item {
        QuickItem::Capture { path, .. }
        | QuickItem::Recorded {
            path,
            format: RecordingFormat::Gif,
            ..
        } => crate::picture::open(&path)
            .map_err(|err| format!("could not open {}: {err}", path.display()))?,
        QuickItem::Recorded {
            path, duration_ms, ..
        } => {
            let ready = crate::ffmpeg::ready(&app).ok_or("ffmpeg is not ready")?;
            crate::ffmpeg::video_frame(
                &ready.path,
                &path,
                crate::ffmpeg::preview_at_ms(Some(duration_ms)),
                THUMB_MAX,
            )?
        }
        _ => return Err(NO_CAPTURE.to_owned()),
    };
    thumbnail_png(image).map(tauri::ipc::Response::new)
}

fn thumbnail_png(image: image::DynamicImage) -> Result<Vec<u8>, String> {
    let small = if image.width() > THUMB_MAX || image.height() > THUMB_MAX {
        image.resize(THUMB_MAX, THUMB_MAX, FilterType::Triangle)
    } else {
        image
    };
    let mut png = Vec::new();
    small
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|err| err.to_string())?;
    Ok(png)
}

#[derive(Debug, PartialEq, Eq)]
enum DragImage {
    Thumbnail,
    AppIcon,
}

fn drag_source(item: &QuickItem) -> Option<(PathBuf, DragImage)> {
    match item {
        QuickItem::Capture { path, .. } => Some((path.clone(), DragImage::Thumbnail)),
        QuickItem::Recorded { path, .. } => Some((path.clone(), DragImage::AppIcon)),
        _ => None,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn quick_drag(generation: u64, app: AppHandle) -> Result<(), String> {
    let item = {
        let state = app.state::<QuickState>();
        let current = lock(&state.current);
        match current.as_ref() {
            Some(shown) if shown.generation == generation => shown.item.clone(),
            _ => return Ok(()),
        }
    };
    let (path, image) = drag_source(&item).ok_or("there is no file on the card")?;
    let path = path
        .canonicalize()
        .map_err(|err| format!("could not find the file: {err}"))?;
    if !path.is_file() {
        return Err("the card's file is no longer available".into());
    }
    let image = match image {
        DragImage::Thumbnail => drag::Image::Raw(thumbnail_png(
            crate::picture::open(&path)
                .map_err(|err| format!("could not open the capture: {err}"))?,
        )?),
        DragImage::AppIcon => drag::Image::Raw(include_bytes!("../icons/128x128.png").to_vec()),
    };
    let (send, receive) = std::sync::mpsc::channel();
    let main_app = app.clone();
    app.run_on_main_thread(move || {
        let result = (|| -> Result<(), String> {
            let state = main_app.state::<QuickState>();
            if lock(&state.current).as_ref().map(|shown| shown.generation) != Some(generation) {
                let _ = send.send(Ok(()));
                return Ok(());
            }
            let window = main_app
                .get_webview_window(LABEL)
                .ok_or("Quick Access is closed")?;
            #[cfg(target_os = "linux")]
            start_gtk_file_drag(
                &window.gtk_window().map_err(|err| err.to_string())?,
                &path,
                image,
                send.clone(),
            )?;
            #[cfg(not(target_os = "linux"))]
            {
                let completed = send.clone();
                drag::start_drag(
                    &window,
                    drag::DragItem::Files(vec![path]),
                    image,
                    move |_, _| {
                        let _ = completed.send(Ok(()));
                    },
                    drag::Options::default(),
                )
                .map_err(|err| format!("could not drag the file: {err}"))?;
            }
            Ok(())
        })();
        if let Err(err) = result {
            let _ = send.send(Err(err));
        }
    })
    .map_err(|err| err.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        receive
            .recv()
            .map_err(|_| "native drag ended without a result".to_owned())?
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(target_os = "linux")]
fn start_gtk_file_drag(
    window: &gtk::ApplicationWindow,
    path: &Path,
    image: drag::Image,
    completed: std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    use gtk::prelude::*;
    use std::{cell::RefCell, rc::Rc};

    let bytes = match image {
        drag::Image::Raw(bytes) => bytes,
        drag::Image::File(path) => std::fs::read(path).map_err(|err| err.to_string())?,
    };
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.write(&bytes).map_err(|err| err.to_string())?;
    loader.close().map_err(|err| err.to_string())?;
    let icon = loader.pixbuf().ok_or("could not decode the drag image")?;
    let uri = gtk::gio::File::for_path(path).uri();
    let handlers = Rc::new(RefCell::new(Vec::<gtk::glib::SignalHandlerId>::new()));

    let data_handler = window.connect_drag_data_get(move |_, _, selection, _, _| {
        selection.set_uris(&[uri.as_str()]);
    });
    handlers.borrow_mut().push(data_handler);
    let end_handlers = handlers.clone();
    let end_handler = window.connect_drag_end(move |window, _| {
        let ids = std::mem::take(&mut *end_handlers.borrow_mut());
        for id in ids {
            window.disconnect(id);
        }
        let _ = completed.send(Ok(()));
    });
    handlers.borrow_mut().push(end_handler);

    let targets = gtk::TargetList::new(&[gtk::TargetEntry::new(
        "text/uri-list",
        gtk::TargetFlags::empty(),
        0,
    )]);
    let context =
        window.drag_begin_with_coordinates(&targets, gtk::gdk::DragAction::COPY, 1, None, -1, -1);
    match context {
        Some(context) => {
            context.drag_set_icon_pixbuf(&icon, 0, 0);
            Ok(())
        }
        None => {
            let ids = std::mem::take(&mut *handlers.borrow_mut());
            for id in ids {
                window.disconnect(id);
            }
            Err("could not start the native file drag".into())
        }
    }
}

fn capture_on_card(state: &QuickState, generation: u64) -> Option<PathBuf> {
    match lock(&state.current).as_ref() {
        Some(Shown {
            generation: current,
            item: QuickItem::Capture { path, .. },
            ..
        }) if *current == generation => Some(path.clone()),
        _ => None,
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn quick_edits(
    generation: u64,
    window: WebviewWindow,
    app: AppHandle,
) -> Result<Option<ShotAnnotations>, String> {
    let Some(path) = capture_on_card(&app.state::<QuickState>(), generation) else {
        return Ok(None);
    };
    let saved = library::annotations_to_draw(&path, &app, &window)?;
    Ok(saved.annotations.is_some().then_some(saved))
}

#[tauri::command(async)]
pub fn quick_image(
    generation: u64,
    state: State<'_, QuickState>,
) -> Result<tauri::ipc::Response, String> {
    let path = capture_on_card(&state, generation).ok_or(NO_CAPTURE)?;
    std::fs::read(&path)
        .map(tauri::ipc::Response::new)
        .map_err(|err| format!("could not open {}: {err}", path.display()))
}

#[tauri::command(async)]
pub fn quick_asset_image(
    generation: u64,
    name: String,
    state: State<'_, QuickState>,
) -> Result<tauri::ipc::Response, String> {
    let path = capture_on_card(&state, generation).ok_or(NO_CAPTURE)?;
    crate::editor::read_asset(&path, &name).map(tauri::ipc::Response::new)
}

fn check_unedited(path: &Path) -> Result<(), String> {
    match crate::editor::read_annotations(path)? {
        Some(_) => Err("This capture has just been edited. Try again.".to_owned()),
        None => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum QuickAction {
    Copy,
    Edit,
    Pin,
    Reveal,
    Open,
    Delete,
    Undo,
    Close,
    CopyOriginal,
    CopyText,
    OpenLink,
}

#[tauri::command]
#[specta::specta]
pub async fn quick_action(
    action: QuickAction,
    generation: u64,
    app: AppHandle,
) -> Result<(), String> {
    let state = app.state::<QuickState>();
    let shown = match &*lock(&state.current) {
        Some(shown) if shown.generation == generation => shown.clone(),
        _ => return Ok(()),
    };
    match (action, &shown.item) {
        (QuickAction::Close, _) => dismiss(&app, generation),
        (
            QuickAction::Delete,
            QuickItem::Capture { path, .. } | QuickItem::Recorded { path, .. },
        ) => {
            check_there(path)?;
            delete(&app, shown.clone(), path)?;
        }
        (QuickAction::Undo, QuickItem::Deleted { .. }) => undo_delete(&app, generation),
        (
            QuickAction::Reveal,
            QuickItem::Capture { path, .. } | QuickItem::Recorded { path, .. },
        ) => {
            app.opener()
                .reveal_item_in_dir(path)
                .map_err(|err| format!("could not show the file in its folder: {err}"))?;
        }
        (QuickAction::Open, QuickItem::Recorded { path, .. }) => {
            app.opener()
                .open_path(path.to_string_lossy(), None::<&str>)
                .map_err(|err| format!("could not open the recording: {err}"))?;
            dismiss(&app, generation);
        }
        (
            QuickAction::Edit,
            QuickItem::Recorded {
                path,
                format: RecordingFormat::Mp4,
                ..
            },
        ) => {
            windows::show_recording_editor(&app, path).map_err(|err| err.to_string())?;
            dismiss(&app, generation);
        }
        (QuickAction::Copy, QuickItem::Capture { path, .. }) => {
            check_unedited(path)?;
            copy_capture(&app, path)?;
        }
        (QuickAction::Copy, QuickItem::Recorded { path, .. }) => {
            check_there(path)?;
            crate::file_clipboard::copy_files(&app, std::slice::from_ref(path))?;
        }
        (QuickAction::Copy, QuickItem::Text { text, .. })
        | (
            QuickAction::CopyOriginal,
            QuickItem::Text {
                original: Some(text),
                ..
            },
        ) => copy_text(&app, text)?,
        (QuickAction::Copy, QuickItem::Code { codes, .. }) => {
            copy_text(&app, &codes::values(codes))?;
        }
        (QuickAction::CopyText, QuickItem::Code { text, .. }) if !text.trim().is_empty() => {
            copy_text(&app, text)?;
        }
        (QuickAction::OpenLink, QuickItem::Code { codes, .. }) => {
            let url = first_link(codes).ok_or("there is no link on the card")?;
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|err| format!("could not open the link: {err}"))?;
            dismiss(&app, generation);
        }
        (QuickAction::Edit, QuickItem::Capture { path, .. }) => {
            windows::show_editor(&app, path).map_err(|err| err.to_string())?;
            dismiss(&app, generation);
        }
        (QuickAction::Pin, QuickItem::Capture { path, .. }) => {
            check_unedited(path)?;
            pin::open(&app, path, false)?;
            dismiss(&app, generation);
        }
        _ => return Err(NO_CAPTURE.to_owned()),
    }
    Ok(())
}

pub fn first_link(codes: &[Code]) -> Option<&str> {
    codes
        .iter()
        .find(|code| code.is_link)
        .map(|code| code.value.trim())
}

fn copy_text(app: &AppHandle, text: &str) -> Result<(), String> {
    crate::file_clipboard::copy_text(app, text)
        .map_err(|err| format!("could not copy the text: {err}"))
}

fn open_image(path: &Path) -> Result<RgbaImage, String> {
    Ok(crate::picture::open(path)
        .map_err(|err| format!("could not open {}: {err}", path.display()))?
        .into_rgba8())
}

pub fn copy_file(app: &AppHandle, path: &Path) -> Result<(), String> {
    crate::file_clipboard::copy_image(app, &open_image(path)?)
}

fn copy_capture(app: &AppHandle, path: &Path) -> Result<(), String> {
    let show_pointer = crate::commands::lock(&app.state::<crate::commands::SettingsState>())
        .get()
        .editor
        .show_pointer
        .unwrap_or(false);
    crate::file_clipboard::copy_image(app, &capture_to_copy(path, show_pointer)?)
}

fn capture_to_copy(path: &Path, show_pointer: bool) -> Result<RgbaImage, String> {
    let image = open_image(path)?;
    let pointer = crate::capture::read_meta(path)
        .and_then(|meta| meta.pointer)
        .filter(|_| show_pointer);
    Ok(match pointer {
        Some(pointer) => crate::pointer::with_pointer(&image, &pointer),
        None => image,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copying_a_capture_draws_the_pointer_only_when_captures_show_it() {
        let dir = tempfile::tempdir().unwrap();
        let image = RgbaImage::from_pixel(32, 32, image::Rgba([10, 20, 30, 255]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        let pointer = crate::capture::CapturedPointer {
            x: 8,
            y: 8,
            hot_x: 0,
            hot_y: 0,
            width: 4,
            height: 4,
            image: base64::Engine::encode(&base64::prelude::BASE64_STANDARD, cursor.into_inner()),
        };
        let saved = crate::capture::save_capture_with_pointer(
            &crate::media::SaveDestination::flat(dir.path()),
            &image,
            crate::capture::CaptureMode::Region,
            &crate::capture::Foreground::default(),
            None,
            Some(pointer),
            chrono::Local::now(),
        )
        .unwrap();
        assert_eq!(capture_to_copy(&saved.path, false).unwrap(), image);
        let drawn = capture_to_copy(&saved.path, true).unwrap();
        assert_eq!(drawn.get_pixel(9, 9).0, [255, 0, 0, 255]);
        assert_eq!(drawn.get_pixel(20, 20).0, [10, 20, 30, 255]);
        assert_eq!(open_image(&saved.path).unwrap(), image);
    }

    #[test]
    fn the_last_capture_is_found_again_after_a_rename_or_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let library = LibraryState::new(crate::library::Library::open_in_memory().unwrap());
        assert_eq!(last_item(None, Some(&library)), None);
        assert_eq!(last_item(None, None), None);

        let taken = dir.path().canonicalize().unwrap().join("taken.png");
        image::RgbaImage::new(8, 6).save(&taken).unwrap();
        let shot = library.add_capture(&taken).unwrap();
        let shown = QuickItem::capture(&taken, (8, 6), true);
        let again = QuickItem::capture(&taken, (8, 6), false);
        assert_eq!(
            last_item(Some(shown.clone()), Some(&library)),
            Some(again.clone())
        );
        assert_eq!(last_item(None, Some(&library)), Some(again));

        library.lock().rename(shot.id, "renamed").unwrap();
        assert_eq!(
            last_item(Some(shown), Some(&library)),
            Some(QuickItem::capture(
                &taken.with_file_name("renamed.png"),
                (8, 6),
                false
            ))
        );
    }

    #[test]
    fn the_card_is_as_tall_as_what_it_says() {
        let text = |text: &str| QuickItem::text(text.into()).height();
        assert_eq!(
            QuickItem::capture(Path::new("/a.png"), (9, 9), true).height(),
            HEIGHT
        );
        assert!(QuickItem::colour([1, 2, 3]).height() < 120.0);
        assert!(text("one line") < text("two\nlines"));
        assert_eq!(text("two\nlines"), text(&"a".repeat(LETTERS_IN_TEXT + 1)));
        assert_eq!(text(&"many\n".repeat(90)), HEIGHT);
        let message = |message: &str| {
            QuickItem::Error {
                message: message.into(),
            }
            .height()
        };
        assert!(message("Short.") < message(&"A longer explanation. ".repeat(4)));
        assert_eq!(message(&"long ".repeat(400)), HEIGHT);
        let tidied = |copied| QuickItem::Text {
            text: "a".into(),
            original: None,
            tidy: Some(TextTidy::Done {
                by: "Ollama".into(),
                format: "plain".into(),
                language: None,
                changed: true,
                copied,
            }),
            misses_letters: false,
        };
        assert!(tidied(false).height() > tidied(true).height());
        let read = |misses_letters| QuickItem::Text {
            text: "a".into(),
            original: None,
            tidy: None,
            misses_letters,
        };
        assert!(read(true).height() > read(false).height());
        let sent = serde_json::to_value(read(true)).unwrap();
        assert_eq!(sent["missesLetters"], true);
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires an isolated X11 display and xdotool"]
    fn gtk_drag_serves_a_delayed_drop() {
        use gtk::{gdk, glib, prelude::*};
        use std::{cell::RefCell, rc::Rc, time::Duration};

        gtk::init().expect("GTK display");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original # capture %.png");
        std::fs::write(&path, include_bytes!("../icons/128x128.png")).unwrap();
        let expected = gtk::gio::File::for_path(&path).uri().to_string();
        assert!(expected.contains("%23"));
        assert!(expected.contains("%25"));
        assert!(expected.contains("%20"));

        let source = gtk::ApplicationWindow::builder()
            .title("Drag source fixture")
            .default_width(160)
            .default_height(160)
            .build();
        source.move_(40, 40);
        source.add_events(gdk::EventMask::BUTTON_PRESS_MASK);
        let target = gtk::Window::builder()
            .title("Delayed URI target fixture")
            .default_width(200)
            .default_height(200)
            .build();
        target.move_(350, 40);
        target.drag_dest_set(
            gtk::DestDefaults::empty(),
            &[gtk::TargetEntry::new(
                "text/uri-list",
                gtk::TargetFlags::empty(),
                0,
            )],
            gdk::DragAction::COPY,
        );
        target.connect_drag_motion(|_, context, _, _, time| {
            context.drag_status(gdk::DragAction::COPY, time);
            true
        });
        target.connect_drag_drop(|target, context, _, _, time| {
            let target = target.clone();
            let context = context.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                target.drag_get_data(&context, &gdk::Atom::intern("text/uri-list"), time);
            });
            true
        });
        let received = Rc::new(RefCell::new(Vec::new()));
        let received_data = received.clone();
        target.connect_drag_data_received(move |_, context, _, _, data, _, time| {
            *received_data.borrow_mut() = data.uris().iter().map(ToString::to_string).collect();
            context.drag_finish(!received_data.borrow().is_empty(), false, time);
        });
        let (send, receive) = std::sync::mpsc::channel();
        let start_error = Rc::new(RefCell::new(None));
        let error = start_error.clone();
        source.connect_button_press_event(move |window, _| {
            if let Err(err) = start_gtk_file_drag(
                window,
                &path,
                drag::Image::Raw(include_bytes!("../icons/128x128.png").to_vec()),
                send.clone(),
            ) {
                *error.borrow_mut() = Some(err);
            }
            glib::Propagation::Stop
        });
        source.show_all();
        target.show_all();
        let main_loop = glib::MainLoop::new(None, false);
        let done = main_loop.clone();
        let completion = Rc::new(RefCell::new(None));
        let result = completion.clone();
        let poll = glib::timeout_add_local(Duration::from_millis(20), move || {
            if let Ok(value) = receive.try_recv() {
                *result.borrow_mut() = Some(value);
                done.quit();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        let deadline_loop = main_loop.clone();
        let deadline =
            glib::timeout_add_local_once(Duration::from_secs(6), move || deadline_loop.quit());
        let mut pointer = std::process::Command::new("sh").args(["-c",
            "sleep 0.5; xdotool mousemove 100 100 mousedown 1; sleep 0.3; xdotool mousemove 120 100; sleep 0.3; xdotool mousemove 430 120; sleep 0.5; xdotool mouseup 1"
        ]).spawn().expect("xdotool fixture");
        main_loop.run();
        assert!(pointer.wait().unwrap().success(), "xdotool fixture failed");
        if completion.borrow().is_some() {
            deadline.remove();
        } else {
            poll.remove();
        }
        source.close();
        target.close();
        assert_eq!(*start_error.borrow(), None);
        assert_eq!(*received.borrow(), vec![expected]);
        assert_eq!(*completion.borrow(), Some(Ok(())));
    }

    #[test]
    fn drag_sources_keep_original_files_and_choose_their_preview() {
        let capture = QuickItem::capture(Path::new("/shots/original.png"), (30, 20), true);
        assert_eq!(
            drag_source(&capture),
            Some(("/shots/original.png".into(), DragImage::Thumbnail))
        );
        for format in [RecordingFormat::Mp4, RecordingFormat::Gif] {
            let path = PathBuf::from(if format == RecordingFormat::Mp4 {
                "/video.mp4"
            } else {
                "/video.gif"
            });
            let recording = QuickItem::Recorded {
                path: path.clone(),
                file_name: "video".into(),
                duration_ms: 100,
                bytes: 42,
                format,
                fallback: None,
            };
            assert_eq!(drag_source(&recording), Some((path, DragImage::AppIcon)));
        }
        for item in [
            QuickItem::colour([0, 0, 0]),
            QuickItem::text("text".into()),
            QuickItem::Code {
                codes: vec![],
                text: String::new(),
            },
            QuickItem::Notice {
                title: "Notice".into(),
                message: String::new(),
            },
            QuickItem::Error {
                message: "error".into(),
            },
            QuickItem::Working {
                message: "working".into(),
            },
        ] {
            assert_eq!(drag_source(&item), None);
        }
    }

    #[test]
    fn the_pointer_is_on_the_card_only_within_its_edges() {
        let over = |x, y| is_over((x, y), (100, 200), (300, 80));
        assert!(over(100.0, 200.0));
        assert!(over(399.0, 279.0));
        assert!(!over(400.0, 240.0));
        assert!(!over(99.0, 240.0));
        assert!(!over(200.0, 280.0));
        assert!(!over(200.0, 199.0));
    }

    #[test]
    fn colours_are_upper_case_hex() {
        assert_eq!(hex_colour([0, 144, 255]), "#0090FF");
        assert_eq!(
            QuickItem::colour([229, 72, 77]),
            QuickItem::Colour {
                hex: "#E5484D".into(),
                rgb: "rgb(229, 72, 77)".into(),
            }
        );
    }

    #[test]
    fn the_card_sits_in_the_bottom_left_of_the_work_area() {
        let corner = Corner::BottomLeft;
        assert_eq!(
            place_in_corner((0, 0), (1920, 1040), 1.0, HEIGHT, corner),
            PhysicalPosition::new(20, 1040 - 232 - 20)
        );
        assert_eq!(
            place_in_corner((1920, 0), (3840, 2160), 2.0, HEIGHT, corner),
            PhysicalPosition::new(1920 + 40, 2160 - 464 - 40)
        );
        assert_eq!(
            place_in_corner((0, 0), (1920, 1040), 1.0, 96.0, corner),
            PhysicalPosition::new(20, 1040 - 96 - 20)
        );
        assert_eq!(
            place_in_corner((0, 100), (800, 200), 1.0, HEIGHT, corner).y,
            100
        );
        assert_eq!(
            place_in_corner((0, 0), (800, 600), 0.0, HEIGHT, corner).x,
            20
        );
    }

    #[test]
    fn the_other_corners_mirror_it() {
        assert_eq!(
            place_in_corner((0, 0), (1920, 1040), 1.0, HEIGHT, Corner::TopRight),
            PhysicalPosition::new(1920 - 336 - 20, 20)
        );
        assert_eq!(
            place_in_corner((0, 0), (1920, 1040), 1.0, HEIGHT, Corner::BottomRight),
            PhysicalPosition::new(1920 - 336 - 20, 1040 - 232 - 20)
        );
        assert_eq!(
            place_in_corner((100, 50), (1920, 1040), 1.0, HEIGHT, Corner::TopLeft),
            PhysicalPosition::new(120, 70)
        );
    }

    #[test]
    fn items_serialise_with_a_kind_tag() {
        let item = QuickItem::capture(Path::new("/x/originals/shot.png"), (30, 20), true);
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["kind"], "capture");
        assert_eq!(json["fileName"], "shot.png");
        assert_eq!(json["width"], 30);
        assert_eq!(json["copied"], true);
        assert!(json.get("note").is_none());
        let noted = serde_json::to_value(item.noted(Some("Not added".into()))).unwrap();
        assert_eq!(noted["note"], "Not added");
        let text = serde_json::to_value(QuickItem::text("hi".into())).unwrap();
        assert_eq!(text, serde_json::json!({ "kind": "text", "text": "hi" }));
        let tidied = serde_json::to_value(QuickItem::Text {
            text: "{\n  \"a\": 1\n}".into(),
            original: Some("{a: 1}".into()),
            tidy: Some(TextTidy::Done {
                by: "Claude Code".into(),
                format: "json".into(),
                language: None,
                changed: true,
                copied: true,
            }),
            misses_letters: false,
        })
        .unwrap();
        assert_eq!(tidied["original"], "{a: 1}");
        assert_eq!(
            tidied["tidy"],
            serde_json::json!({
                "state": "done", "by": "Claude Code", "format": "json", "language": null,
                "changed": true, "copied": true,
            })
        );
        let working = serde_json::to_value(TextTidy::Working { by: "Codex".into() }).unwrap();
        assert_eq!(
            working,
            serde_json::json!({ "state": "working", "by": "Codex" })
        );
    }

    #[test]
    fn code_items_serialise_their_codes() {
        let item = QuickItem::Code {
            codes: vec![
                Code::new("QR code", "https://example.com"),
                Code::new("Code 128", "ABC-123"),
            ],
            text: "Scan me".into(),
        };
        assert_eq!(
            serde_json::to_value(&item).unwrap(),
            serde_json::json!({
                "kind": "code",
                "codes": [
                    { "format": "QR code", "value": "https://example.com", "isLink": true },
                    { "format": "Code 128", "value": "ABC-123", "isLink": false },
                ],
                "text": "Scan me",
            })
        );
    }

    #[test]
    fn actions_deserialise_from_camel_case() {
        let action = |name: &str| serde_json::from_value::<QuickAction>(name.into()).unwrap();
        assert_eq!(action("copyText"), QuickAction::CopyText);
        assert_eq!(action("openLink"), QuickAction::OpenLink);
        assert_eq!(action("copyOriginal"), QuickAction::CopyOriginal);
    }

    #[test]
    fn open_link_picks_the_first_link() {
        let codes = [
            Code::new("Code 128", "ABC-123"),
            Code::new("QR code", " https://one.example \n"),
            Code::new("QR code", "https://two.example"),
        ];
        assert_eq!(first_link(&codes), Some("https://one.example"));
        assert_eq!(first_link(&codes[..1]), None);
        assert_eq!(first_link(&[]), None);
    }
}
