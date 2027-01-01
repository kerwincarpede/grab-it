use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use serde::Serialize;
use serde_json::Value;
use tauri::{Emitter, Manager, State, ipc::InvokeBody};
use tauri_plugin_clipboard_manager::ClipboardExt;

use image::{DynamicImage, ImageDecoder, RgbaImage, metadata::Orientation};

use crate::rt::{AppHandle, WebviewWindow};
use crate::{
    capture::{Rect, annotations_path},
    library::{LibraryState, Neighbour},
    ocr::OcrLine,
};

pub const ANNOTATIONS_VERSION: u64 = 1;
pub const EXPORT_PATH_HEADER: &str = "x-export-path";

struct OpenCapture {
    path: PathBuf,
    shown: Option<u64>,
    has_window: bool,
}

#[derive(Default)]
pub struct EditorState(Mutex<HashMap<String, OpenCapture>>);

#[derive(Debug, PartialEq, Eq)]
pub enum Claim {
    Taken,
    Opening,
    OpenIn(String),
}

fn digest(picture: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    picture.hash(&mut hasher);
    hasher.finish()
}

fn label_of(open: &HashMap<String, OpenCapture>, path: &Path) -> Option<String> {
    let wanted = fs::canonicalize(path).ok();
    open.iter()
        .find(|(_, open)| {
            open.path == path
                || wanted.as_ref().is_some_and(|wanted| {
                    fs::canonicalize(&open.path).ok().as_ref() == Some(wanted)
                })
        })
        .map(|(label, _)| label.clone())
}

impl EditorState {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, OpenCapture>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn insert(&self, label: &str, path: PathBuf) {
        let open = OpenCapture {
            path,
            shown: None,
            has_window: true,
        };
        self.lock().insert(label.to_owned(), open);
    }

    pub fn claim(&self, label: &str, path: &Path) -> Claim {
        let mut open = self.lock();
        if let Some(other) = label_of(&open, path) {
            return match open[&other].has_window {
                true => Claim::OpenIn(other),
                false => Claim::Opening,
            };
        }
        let claimed = OpenCapture {
            path: path.to_path_buf(),
            shown: None,
            has_window: false,
        };
        open.insert(label.to_owned(), claimed);
        Claim::Taken
    }

    pub fn opened(&self, label: &str) {
        if let Some(open) = self.lock().get_mut(label) {
            open.has_window = true;
        }
    }

    pub fn remove(&self, label: &str) {
        self.lock().remove(label);
    }

    pub fn label_for(&self, path: &Path) -> Option<String> {
        label_of(&self.lock(), path)
    }

    fn show(&self, label: &str, path: &Path, picture: &[u8]) {
        if let Some(open) = self.lock().get_mut(label).filter(|open| open.path == path) {
            open.shown = Some(digest(picture));
        }
    }

    pub(crate) fn check_still_shown(&self, label: &str, path: &Path) -> Result<(), String> {
        let shown = self
            .lock()
            .get(label)
            .filter(|open| open.path == path)
            .and_then(|open| open.shown);
        let Some(shown) = shown else {
            return Ok(());
        };
        match fs::read(path).is_ok_and(|picture| digest(&picture) == shown) {
            true => Ok(()),
            false => Err(
                "Another app has changed this picture. Close the editor and open it again."
                    .to_owned(),
            ),
        }
    }

    pub(crate) fn path_for(&self, label: &str) -> Result<PathBuf, String> {
        self.lock()
            .get(label)
            .map(|open| open.path.clone())
            .ok_or_else(|| "this window is not an editor".to_owned())
    }
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorInfo {
    pub path: PathBuf,
    pub file_name: String,
    pub annotations: Option<Value>,
    pub scale_factor: Option<f64>,
    pub pointer: Option<crate::capture::CapturedPointer>,
    pub has_newer: bool,
    pub has_older: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum EditorStepped {
    Moved,
    Focused,
    Stayed,
}

fn neighbour(app: &AppHandle, path: &Path, direction: Neighbour) -> Option<PathBuf> {
    let library = app.try_state::<LibraryState>()?;
    let library = library.lock();
    library.neighbour_image(path, direction).ok().flatten()
}

pub fn editor_title(capture: &Path) -> String {
    let file_name = capture
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{file_name} - Grab-it Editor")
}

pub const BACKDROP_IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];
pub const BACKDROP_IMAGE_MAX_BYTES: u64 = 64 * 1024 * 1024;

pub fn read_backdrop_image(path: &Path) -> Result<Vec<u8>, String> {
    read_checked_image(path, "backdrop image")
}

fn read_checked_image(path: &Path, what: &str) -> Result<Vec<u8>, String> {
    let extension = image_extension(path);
    if !BACKDROP_IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return Err(format!("the {what} must be a PNG, JPEG, WebP or GIF image"));
    }
    let size = fs::metadata(path)
        .map_err(|err| format!("could not open {}: {err}", path.display()))?
        .len();
    if size > BACKDROP_IMAGE_MAX_BYTES {
        return Err(format!("the {what} is too large"));
    }
    fs::read(path).map_err(|err| format!("could not open {}: {err}", path.display()))
}

fn image_extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub const BACKDROP_PRESETS_DIR: &str = "backdrop-presets";

pub fn save_preset_image(dir: &Path, source: &Path) -> Result<PathBuf, String> {
    let bytes = read_backdrop_image(source)?;
    let canonical_dir = fs::canonicalize(dir).ok();
    let source_dir = source
        .parent()
        .and_then(|parent| fs::canonicalize(parent).ok());
    if canonical_dir.is_some() && canonical_dir == source_dir {
        return Ok(source.to_path_buf());
    }
    let stem = file_stem_or(source, "backdrop");
    save_fresh(dir, &stem, &image_extension(source), &bytes)
        .map_err(|err| format!("could not save the preset image: {err}"))
}

fn file_stem_or(path: &Path, fallback: &str) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

const STAMP_DIGITS: usize = 13;

fn save_fresh(dir: &Path, stem: &str, extension: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or_default();
    for attempt in 0..1000 {
        let name = match attempt {
            0 => format!("{stem}-{stamp}.{extension}"),
            n => format!("{stem}-{stamp}-{n}.{extension}"),
        };
        let target = dir.join(name);
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target);
        match file {
            Ok(mut file) => {
                use std::io::Write;
                return file
                    .write_all(bytes)
                    .map(|()| target)
                    .map_err(|err| err.to_string());
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
    Err("no free file name".to_owned())
}

pub(crate) fn is_asset_name(name: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let is_stamp = |text: &str| text.len() == STAMP_DIGITS && digits(text);
    let Some((stem, _)) = name.rsplit_once('.') else {
        return false;
    };
    let Some((rest, last)) = stem.rsplit_once('-') else {
        return false;
    };
    is_stamp(last)
        || (last.len() <= 3
            && digits(last)
            && rest
                .rsplit_once('-')
                .is_some_and(|(_, stamp)| is_stamp(stamp)))
}

pub fn add_image_file(capture: &Path, source: &Path) -> Result<String, String> {
    let bytes = read_checked_image(source, "image")?;
    let stem = file_stem_or(source, "image");
    save_asset(capture, &stem, &image_extension(source), &bytes)
}

pub fn add_rgba_image(
    capture: &Path,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<String, String> {
    let image = RgbaImage::from_raw(width, height, rgba.to_vec())
        .filter(|_| width > 0 && height > 0)
        .ok_or("the clipboard image is empty or malformed")?;
    let mut png = io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|err| format!("could not encode the pasted image: {err}"))?;
    save_asset(capture, "pasted", "png", &png.into_inner())
}

fn save_asset(capture: &Path, stem: &str, extension: &str, bytes: &[u8]) -> Result<String, String> {
    let dir = crate::capture::assets_dir(capture);
    let path = save_fresh(&dir, stem, extension, bytes)
        .map_err(|err| format!("could not add the image: {err}"))?;
    Ok(path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default())
}

pub fn read_asset(capture: &Path, name: &str) -> Result<Vec<u8>, String> {
    let mut components = Path::new(name).components();
    let plain = matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    );
    if !plain {
        return Err("not an image added to this capture".to_owned());
    }
    let dir = crate::capture::assets_dir(capture);
    let path = dir.join(name);
    let inside = match (fs::canonicalize(&dir), fs::canonicalize(&path)) {
        (Ok(dir), Ok(file)) => file.parent() == Some(dir.as_path()),
        _ => false,
    };
    if !inside {
        return Err("the added image is missing".to_owned());
    }
    read_checked_image(&path, "image")
}

const PICTURE_FORMAT: &str = "format";

fn is_png(picture: &Path) -> bool {
    image_extension(picture) == "png"
}

fn own_annotations_path(picture: &Path) -> PathBuf {
    if is_png(picture) {
        return annotations_path(picture);
    }
    let name = picture.file_name().unwrap_or_default().to_string_lossy();
    picture.with_file_name(format!("{name}{}", crate::capture::ANNOTATIONS_SUFFIX))
}

fn namesakes(picture: &Path) -> Vec<PathBuf> {
    let folder = picture.parent().unwrap_or_else(|| Path::new(""));
    let folder = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| picture.with_file_name(entry.file_name()))
        .filter(|other| other.file_name() != picture.file_name())
        .filter(|other| other.file_stem() == picture.file_stem())
        .filter(|other| image::ImageFormat::from_path(other).is_ok())
        .collect()
}

pub(crate) fn annotation_files(picture: &Path) -> Vec<PathBuf> {
    let own = own_annotations_path(picture);
    let shared = annotations_path(picture);
    if namesakes(picture).is_empty() {
        let mut files = vec![shared.clone()];
        files.extend((own != shared).then_some(own));
        files
    } else if own == shared && is_for_any_format(&shared) {
        Vec::new()
    } else {
        vec![own]
    }
}

pub(crate) fn shares_its_name(picture: &Path) -> bool {
    !namesakes(picture).is_empty()
}

fn read_json(path: &Path) -> Result<Option<Value>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("could not read {}: {err}", path.display())),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|err| format!("could not parse {}: {err}", path.display()))
}

fn is_for_any_format(shared: &Path) -> bool {
    matches!(read_json(shared), Ok(Some(saved)) if saved.get(PICTURE_FORMAT).is_none())
}

pub fn read_annotations(picture: &Path) -> Result<Option<Value>, String> {
    let saved = match read_json(&own_annotations_path(picture))? {
        None if !is_png(picture) => read_json(&annotations_path(picture))?
            .filter(|shared| shared.get(PICTURE_FORMAT).is_none()),
        saved => saved,
    };
    let Some(mut saved) = saved else {
        return Ok(None);
    };
    validate_annotations(&saved)?;
    if let Some(saved) = saved.as_object_mut() {
        saved.remove(PICTURE_FORMAT);
    }
    Ok(Some(saved))
}

fn keep_for_namesakes(png: &Path) -> Result<(), String> {
    let shared = annotations_path(png);
    if !is_for_any_format(&shared) {
        return Ok(());
    }
    for other in namesakes(png) {
        let own = own_annotations_path(&other);
        if own != shared && !own.exists() {
            let saved = fs::read(&shared).map_err(|err| err.to_string())?;
            crate::whole_file::replace(&own, &saved)
                .map_err(|err| format!("could not save annotations: {err}"))?;
        }
    }
    Ok(())
}

pub fn write_annotations(picture: &Path, annotations: &Value) -> Result<(), String> {
    validate_annotations(annotations)?;
    let mut annotations = annotations.clone();
    if is_png(picture) {
        keep_for_namesakes(picture)?;
        annotations[PICTURE_FORMAT] = "png".into();
    }
    let path = own_annotations_path(picture);
    let tmp = path.with_extension("tmp");
    let mut json = serde_json::to_string_pretty(&annotations).map_err(|err| err.to_string())?;
    json.push('\n');
    fs::write(&tmp, json)
        .and_then(|()| fs::rename(&tmp, &path))
        .map_err(|err| format!("could not save annotations: {err}"))
}

pub fn clear_annotations(png: &Path) -> Result<(), String> {
    let shared = annotations_path(png);
    if is_png(png) {
        keep_for_namesakes(png)?;
    } else if is_for_any_format(&shared) {
        if shares_its_name(png) {
            return write_annotations(
                png,
                &serde_json::json!({ "version": ANNOTATIONS_VERSION, "shapes": [] }),
            );
        }
        fs::remove_file(&shared).map_err(|err| format!("could not clear annotations: {err}"))?;
    }
    match fs::remove_file(own_annotations_path(png)) {
        Ok(()) => {
            let _ = fs::remove_file(crate::library::thumb_path(png));
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("could not clear annotations: {err}")),
    }
}

fn keep_guide_numbers(png: &Path, annotations: &mut Value) {
    let Ok(Some(saved)) = read_annotations(png) else {
        return;
    };
    let shapes = annotations.get_mut("shapes").and_then(Value::as_array_mut);
    for shape in shapes.into_iter().flatten() {
        let number = saved["shapes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|kept| kept["id"].is_string() && kept["id"] == shape["id"])
            .and_then(|kept| kept.get("number"));
        if let (Some(current), Some(number)) = (shape.get_mut("number"), number) {
            current.clone_from(number);
        }
    }
}

pub fn validate_annotations(value: &Value) -> Result<(), String> {
    let version = value.get("version").and_then(Value::as_u64);
    if version != Some(ANNOTATIONS_VERSION) {
        return Err(format!(
            "unsupported annotations version {}",
            value.get("version").unwrap_or(&Value::Null)
        ));
    }
    if !value.get("shapes").is_some_and(Value::is_array) {
        return Err("annotations need a `shapes` list".to_owned());
    }
    Ok(())
}

pub fn check_export_target(capture: &Path, target: &Path) -> Result<(), String> {
    let same = |a: &Path, b: &Path| {
        a == b
            || matches!(
                (fs::canonicalize(a), fs::canonicalize(b)),
                (Ok(a), Ok(b)) if a == b
            )
    };
    let protected = [
        capture.to_path_buf(),
        annotations_path(capture),
        own_annotations_path(capture),
        crate::capture::meta_path(capture),
    ];
    if protected.iter().any(|path| same(path, target)) {
        return Err("export would overwrite the original capture; choose another file".to_owned());
    }
    let assets = crate::capture::assets_dir(capture);
    if target.parent().is_some_and(|parent| same(parent, &assets)) {
        return Err(
            "export would overwrite an image added to the capture; choose another file".to_owned(),
        );
    }
    Ok(())
}

pub fn percent_decode(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                .ok_or("bad escape in export path")?;
            out.push(hex);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "export path is not UTF-8".to_owned())
}

fn raw_body(request: &tauri::ipc::Request<'_>) -> Result<Vec<u8>, String> {
    match request.body() {
        InvokeBody::Raw(bytes) => Ok(bytes.clone()),
        _ => Err("expected image bytes".to_owned()),
    }
}

#[tauri::command]
#[specta::specta]
pub fn editor_info(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, EditorState>,
) -> Result<EditorInfo, String> {
    let path = state.path_for(window.label())?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let annotations = read_annotations(&path)?;
    let meta = crate::capture::read_meta(&path);
    let scale_factor =
        crate::capture::valid_scale(meta.as_ref().and_then(|meta| meta.scale_factor));
    let pointer = meta.and_then(|meta| meta.pointer);
    let has_newer = neighbour(&app, &path, Neighbour::Newer).is_some();
    let has_older = neighbour(&app, &path, Neighbour::Older).is_some();
    Ok(EditorInfo {
        path,
        file_name,
        annotations,
        scale_factor,
        pointer,
        has_newer,
        has_older,
    })
}

#[tauri::command]
#[specta::specta]
pub fn editor_step(
    direction: Neighbour,
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, EditorState>,
) -> Result<EditorStepped, String> {
    let path = state.path_for(window.label())?;
    let Some(next) = neighbour(&app, &path, direction) else {
        return Ok(EditorStepped::Stayed);
    };
    if let Some(other) = state
        .label_for(&next)
        .filter(|label| label != window.label())
        .and_then(|label| app.get_webview_window(&label))
    {
        crate::windows::bring_to_front(&other).map_err(|err| err.to_string())?;
        return Ok(EditorStepped::Focused);
    }
    window
        .set_title(&editor_title(&next))
        .map_err(|err| err.to_string())?;
    state.insert(window.label(), next);
    Ok(EditorStepped::Moved)
}

#[tauri::command]
pub fn editor_backdrop_image(path: PathBuf) -> Result<tauri::ipc::Response, String> {
    read_backdrop_image(&path).map(tauri::ipc::Response::new)
}

#[tauri::command]
#[specta::specta]
pub fn save_backdrop_preset_image(path: PathBuf, app: AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("could not find the app data folder: {err}"))?
        .join(BACKDROP_PRESETS_DIR);
    save_preset_image(&dir, &path)
}

#[tauri::command(async)]
#[specta::specta]
pub fn editor_add_image_file(
    path: PathBuf,
    window: WebviewWindow,
    state: State<'_, EditorState>,
) -> Result<String, String> {
    let capture = state.path_for(window.label())?;
    add_image_file(&capture, &path)
}

#[tauri::command(async)]
#[specta::specta]
pub fn editor_add_clipboard_image(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, EditorState>,
) -> Result<String, String> {
    let capture = state.path_for(window.label())?;
    let image = app
        .clipboard()
        .read_image()
        .map_err(|_| "the clipboard has no image".to_owned())?;
    add_rgba_image(&capture, image.rgba(), image.width(), image.height())
}

#[tauri::command(async)]
pub fn editor_asset_image(
    name: String,
    window: WebviewWindow,
    state: State<'_, EditorState>,
) -> Result<tauri::ipc::Response, String> {
    let capture = state.path_for(window.label())?;
    read_asset(&capture, &name).map(tauri::ipc::Response::new)
}

#[tauri::command]
pub fn editor_image(
    window: WebviewWindow,
    state: State<'_, EditorState>,
) -> Result<tauri::ipc::Response, String> {
    let path = state.path_for(window.label())?;
    let bytes =
        fs::read(&path).map_err(|err| format!("could not open {}: {err}", path.display()))?;
    state.show(window.label(), &path, &bytes);
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
#[specta::specta]
pub fn editor_save_annotations(
    mut annotations: Value,
    window: WebviewWindow,
    state: State<'_, EditorState>,
) -> Result<(), String> {
    let path = state.path_for(window.label())?;
    if annotations.is_null() {
        clear_annotations(&path)?;
    } else {
        keep_guide_numbers(&path, &mut annotations);
        write_annotations(&path, &annotations)?;
    }
    let _ = window.emit(crate::library::LIBRARY_CHANGED_EVENT, ());
    Ok(())
}

#[tauri::command(async)]
pub fn editor_copy(request: tauri::ipc::Request<'_>, app: AppHandle) -> Result<(), String> {
    let png = raw_body(&request)?;
    let image = crate::picture::from_png(&png)
        .map_err(|err| format!("could not decode the image: {err}"))?
        .into_rgba8();
    crate::file_clipboard::copy_image(&app, &image)
}

#[tauri::command(async)]
pub fn editor_export(
    request: tauri::ipc::Request<'_>,
    window: WebviewWindow,
    state: State<'_, EditorState>,
) -> Result<(), String> {
    let capture = state.path_for(window.label())?;
    let target = request
        .headers()
        .get(EXPORT_PATH_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or("missing export path")
        .and_then(|value| percent_decode(value).map_err(|_| "bad export path"))?;
    let target = PathBuf::from(target);
    check_export_target(&capture, &target)?;
    let bytes = encode_export(raw_body(&request)?, &target)?;
    crate::whole_file::replace(&target, &bytes).map_err(|err| format!("could not export: {err}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportEncoding {
    AsSent,
    Image(image::ImageFormat),
    Pdf,
}

fn export_encoding(target: &Path) -> ExportEncoding {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let ending = |endings: &[&str]| endings.iter().any(|ending| name.ends_with(ending));
    if ending(&[".webp"]) {
        ExportEncoding::Image(image::ImageFormat::WebP)
    } else if ending(&[".gif"]) {
        ExportEncoding::Image(image::ImageFormat::Gif)
    } else if ending(&[".tif", ".tiff"]) {
        ExportEncoding::Image(image::ImageFormat::Tiff)
    } else if ending(&[".bmp"]) {
        ExportEncoding::Image(image::ImageFormat::Bmp)
    } else if ending(&[".pdf"]) {
        ExportEncoding::Pdf
    } else {
        ExportEncoding::AsSent
    }
}

const WEBP_MAX_SIDE: u32 = 16_384;

pub(crate) fn check_webp_size((width, height): (u32, u32)) -> Result<(), String> {
    if width.max(height) <= WEBP_MAX_SIDE {
        return Ok(());
    }
    Err(format!(
        "a WebP image can be at most {WEBP_MAX_SIDE} pixels wide or tall, and this one is {width} × {height}. Choose another format, such as PNG."
    ))
}

pub fn encode_export(bytes: Vec<u8>, target: &Path) -> Result<Vec<u8>, String> {
    let encoding = export_encoding(target);
    if encoding == ExportEncoding::AsSent {
        return Ok(bytes);
    }
    let image = crate::picture::from_png(&bytes)
        .map_err(|err| format!("could not decode the image: {err}"))?;
    match encoding {
        ExportEncoding::AsSent => Ok(bytes),
        ExportEncoding::Pdf => pdf_with_image(&image.into_rgb8()),
        ExportEncoding::Image(image::ImageFormat::Tiff) => tiff_with_alpha(&image.into_rgba8()),
        ExportEncoding::Image(format) => {
            let image = match format {
                image::ImageFormat::WebP => {
                    check_webp_size((image.width(), image.height()))?;
                    image::DynamicImage::ImageRgba8(image.into_rgba8())
                }
                _ => image::DynamicImage::ImageRgb8(image.into_rgb8()),
            };
            let mut out = io::Cursor::new(Vec::new());
            image
                .write_to(&mut out, format)
                .map_err(|err| format!("could not encode the image: {err}"))?;
            Ok(out.into_inner())
        }
    }
}

fn tiff_with_alpha(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let failed = |err: tiff::TiffError| format!("could not encode the image: {err}");
    let mut out = io::Cursor::new(Vec::new());
    {
        let mut encoder = tiff::encoder::TiffEncoder::new(&mut out).map_err(failed)?;
        let mut tiff = encoder
            .new_image::<tiff::encoder::colortype::RGBA8>(image.width(), image.height())
            .map_err(failed)?;
        tiff.encoder()
            .write_tag(
                tiff::tags::Tag::ExtraSamples,
                &[tiff::tags::ExtraSamples::UnassociatedAlpha][..],
            )
            .map_err(failed)?;
        tiff.write_data(image.as_raw()).map_err(failed)?;
    }
    Ok(out.into_inner())
}

fn pdf_points(px: u32) -> String {
    let quarters = u64::from(px) * 3;
    let fraction = ["", ".25", ".5", ".75"][(quarters % 4) as usize];
    format!("{}{fraction}", quarters / 4)
}

fn pdf_with_image(image: &image::RgbImage) -> Result<Vec<u8>, String> {
    use std::io::Write as _;

    let (width, height) = image.dimensions();
    let (page_width, page_height) = (pdf_points(width), pdf_points(height));
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(image.as_raw())
        .map_err(|err| format!("could not compress the image: {err}"))?;
    let pixels = encoder
        .finish()
        .map_err(|err| format!("could not compress the image: {err}"))?;
    let content = format!("q {page_width} 0 0 {page_height} 0 0 cm /Im0 Do Q");

    let mut pdf: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    let mut object = |pdf: &mut Vec<u8>, body: &[u8]| {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };
    object(&mut pdf, b"<< /Type /Catalog /Pages 2 0 R >>");
    object(&mut pdf, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    object(
        &mut pdf,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_width} {page_height}] \
             /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        )
        .as_bytes(),
    );
    let mut xobject = format!(
        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} \
         /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
        pixels.len()
    )
    .into_bytes();
    xobject.extend_from_slice(&pixels);
    xobject.extend_from_slice(b"\nendstream");
    object(&mut pdf, &xobject);
    object(
        &mut pdf,
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .as_bytes(),
    );

    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f\r\n", offsets.len() + 1).as_bytes(),
    );
    for offset in &offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    Ok(pdf)
}

pub fn stored_lines(library: &LibraryState, png: &Path) -> Option<Vec<OcrLine>> {
    let library = library.lock();
    let id = library.id_for_path(png).ok().flatten()?;
    if library.has_old_contents(id) {
        return None;
    }
    library.lines(id).ok().flatten()
}

pub fn capture_lines(
    library: Option<&LibraryState>,
    png: &Path,
    read: impl FnOnce(&RgbaImage) -> Result<Vec<OcrLine>, String>,
) -> Result<Vec<OcrLine>, String> {
    if let Some(lines) = library.and_then(|library| stored_lines(library, png))
        && !picture_decoder(png).is_ok_and(|(_, turn)| turn != Orientation::NoTransforms)
    {
        return Ok(lines);
    }
    read(&open_as_shown(png)?.into_rgba8())
}

fn page_turns(format: image::ImageFormat) -> bool {
    format == image::ImageFormat::Jpeg
        || (format == image::ImageFormat::Png && cfg!(not(target_os = "linux")))
        || cfg!(target_os = "macos")
}

fn picture_decoder(path: &Path) -> Result<(impl ImageDecoder, Orientation), String> {
    let fail = |err: &dyn std::fmt::Display| format!("could not open {}: {err}", path.display());
    let mut reader = image::ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|err| fail(&err))?;
    reader.limits(crate::picture::limits());
    let turns = reader.format().is_some_and(page_turns);
    let mut decoder = reader.into_decoder().map_err(|err| fail(&err))?;
    let turn = (!turns)
        .then_some(Orientation::NoTransforms)
        .or_else(|| decoder.orientation().ok())
        .unwrap_or(Orientation::NoTransforms);
    Ok((decoder, turn))
}

pub(crate) fn open_as_shown(path: &Path) -> Result<DynamicImage, String> {
    let (decoder, turn) = picture_decoder(path)?;
    let mut image = crate::picture::from_decoder(decoder, crate::picture::gamma(path))
        .map_err(|err| format!("could not open {}: {err}", path.display()))?;
    image.apply_orientation(turn);
    Ok(image)
}

#[tauri::command(async)]
#[specta::specta]
pub fn editor_words(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, EditorState>,
) -> Result<Vec<OcrLine>, String> {
    let path = state.path_for(window.label())?;
    state.check_still_shown(window.label(), &path)?;
    let library = app.try_state::<LibraryState>();
    let lines = capture_lines(library.as_deref(), &path, |image| {
        crate::ocr::read_now(&app, image).map_err(|err| err.to_string())
    })?;
    state.check_still_shown(window.label(), &path)?;
    Ok(lines)
}

#[tauri::command(async)]
#[specta::specta]
pub fn editor_faces(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, EditorState>,
) -> Result<Vec<Rect>, String> {
    let path = state.path_for(window.label())?;
    let image = open_as_shown(&path)?.into_rgba8();
    state.check_still_shown(window.label(), &path)?;
    crate::faces::detect_now(&app, &image).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn word_line(text: &str, x: i32) -> OcrLine {
        let rect = Rect {
            x,
            y: 10,
            width: 40,
            height: 12,
        };
        OcrLine {
            text: text.to_owned(),
            rect,
            words: vec![crate::ocr::OcrWord {
                text: text.to_owned(),
                rect,
            }],
        }
    }

    fn library_with_capture(dir: &Path) -> (LibraryState, PathBuf, i64) {
        let originals = dir.join(crate::capture::ORIGINALS_DIR);
        fs::create_dir_all(&originals).unwrap();
        let png = originals.join("Grab-it 2026-03-07 09-00-00.png");
        RgbaImage::from_pixel(64, 32, image::Rgba([255, 255, 255, 255]))
            .save(&png)
            .unwrap();
        let mut library = crate::library::Library::open_in_memory().unwrap();
        let id = library.add_capture(&png).unwrap().id;
        (LibraryState::new(library), png, id)
    }

    #[test]
    fn stored_word_boxes_are_used_without_reading() {
        let dir = tempfile::tempdir().unwrap();
        let (library, png, id) = library_with_capture(dir.path());
        let lines = vec![word_line("stored", 4)];
        library.lock().set_ocr_lines(id, &lines).unwrap();
        let read = capture_lines(Some(&library), &png, |_| {
            panic!("the stored boxes should be used")
        });
        assert_eq!(read, Ok(lines));
    }

    #[test]
    fn stored_boxes_of_a_picture_changed_since_are_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let (library, png, id) = library_with_capture(dir.path());
        library
            .lock()
            .set_ocr_lines(id, &[word_line("stored", 4)])
            .unwrap();
        RgbaImage::new(90, 70).save(&png).unwrap();
        let fresh = vec![word_line("fresh", 9)];
        let read = capture_lines(Some(&library), &png, |_| Ok(fresh.clone()));
        assert_eq!(read, Ok(fresh));
    }

    #[test]
    fn a_capture_without_stored_boxes_is_read_now() {
        let dir = tempfile::tempdir().unwrap();
        let (library, png, _) = library_with_capture(dir.path());
        let mut seen = None;
        let read = capture_lines(Some(&library), &png, |image| {
            seen = Some(image.dimensions());
            Ok(vec![word_line("fresh", 8)])
        });
        assert_eq!(read, Ok(vec![word_line("fresh", 8)]));
        assert_eq!(seen, Some((64, 32)));
    }

    #[test]
    fn a_picture_opened_as_shown_has_the_shared_memory_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.png");
        for (width, height, refused) in [(5120, 30_000, false), (60_000, 60_000, true)] {
            std::fs::write(&path, crate::picture::tests::png_claiming(width, height)).unwrap();
            let err = open_as_shown(&path).expect_err("the file holds four pixels");
            assert_eq!(err.contains("Memory limit exceeded"), refused, "{err}");
        }
    }

    fn turned_photo(path: &Path) {
        use image::ImageEncoder;
        let mut photo = image::RgbImage::from_pixel(64, 32, image::Rgb([255, 255, 255]));
        for (x, y) in (0..16).flat_map(|x| (0..16).map(move |y| (x, y))) {
            photo.put_pixel(x, y, image::Rgb([0, 0, 0]));
        }
        let turned_right = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let file = fs::File::create(path).unwrap();
        if path.extension().unwrap() == "png" {
            let mut encoder = image::codecs::png::PngEncoder::new(file);
            encoder.set_exif_metadata(turned_right.to_vec()).unwrap();
            encoder
                .write_image(&photo, 64, 32, image::ExtendedColorType::Rgb8)
                .unwrap();
        } else {
            let mut encoder = image::codecs::jpeg::JpegEncoder::new(file);
            encoder.set_exif_metadata(turned_right.to_vec()).unwrap();
            encoder
                .write_image(&photo, 64, 32, image::ExtendedColorType::Rgb8)
                .unwrap();
        }
    }

    #[test]
    fn a_photo_is_read_the_way_up_that_the_page_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("photo.jpg");
        turned_photo(&photo);
        capture_lines(None, &photo, |image| {
            assert_eq!(image.dimensions(), (32, 64));
            assert!(image.get_pixel(28, 4).0[0] < 60);
            assert!(image.get_pixel(4, 4).0[0] > 200);
            Ok(vec![])
        })
        .unwrap();
    }

    #[test]
    fn stored_boxes_of_a_picture_the_page_turns_are_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let (_, png, _) = library_with_capture(dir.path());
        turned_photo(&png);
        let mut library = crate::library::Library::open_in_memory().unwrap();
        let id = library.add_capture(&png).unwrap().id;
        let library = LibraryState::new(library);
        library
            .lock()
            .set_ocr_lines(id, &[word_line("stored", 4)])
            .unwrap();
        let read = capture_lines(Some(&library), &png, |image| {
            assert_eq!(image.dimensions(), (32, 64));
            Ok(vec![word_line("fresh", 8)])
        });
        let expected = if cfg!(target_os = "linux") {
            "stored"
        } else {
            "fresh"
        };
        assert_eq!(read.unwrap()[0].text, expected);
    }

    #[test]
    fn a_capture_outside_the_library_is_read_now() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("loose.png");
        RgbaImage::new(10, 10).save(&png).unwrap();
        let library = LibraryState::new(crate::library::Library::open_in_memory().unwrap());
        assert_eq!(
            capture_lines(Some(&library), &png, |_| Ok(vec![word_line("loose", 0)])),
            Ok(vec![word_line("loose", 0)])
        );
        assert_eq!(capture_lines(None, &png, |_| Ok(vec![])), Ok(vec![]));
        assert!(capture_lines(None, &dir.path().join("gone.png"), |_| Ok(vec![])).is_err());
    }

    #[test]
    fn reading_failures_reach_the_editor() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("loose.png");
        RgbaImage::new(10, 10).save(&png).unwrap();
        assert_eq!(
            capture_lines(None, &png, |_| Err("no models".to_owned())),
            Err("no models".to_owned())
        );
    }

    #[test]
    fn label_for_matches_any_spelling_of_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let originals = dir.path().join("originals");
        fs::create_dir_all(&originals).unwrap();
        let png = originals.join("shot.png");
        fs::write(&png, b"png").unwrap();
        let other = originals.join("other.png");
        fs::write(&other, b"png").unwrap();
        let spelled = originals.join("..").join("originals").join("shot.png");
        let canonical = fs::canonicalize(&png).unwrap();

        let state = EditorState::default();
        state.insert("editor-1", spelled.clone());
        state.insert("editor-2", other.clone());
        assert_eq!(state.label_for(&canonical).as_deref(), Some("editor-1"));
        assert_eq!(state.label_for(&spelled).as_deref(), Some("editor-1"));
        assert_eq!(state.label_for(&png).as_deref(), Some("editor-1"));

        let state = EditorState::default();
        state.insert("editor-3", canonical);
        assert_eq!(state.label_for(&spelled).as_deref(), Some("editor-3"));
        assert_eq!(state.label_for(&dir.path().join("missing.png")), None);
    }

    #[test]
    fn one_of_several_editors_opened_at_once_gets_the_capture() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        fs::write(&png, b"png").unwrap();
        let spelled = dir.path().join(".").join("shot.png");
        let state = EditorState::default();
        let claims: Vec<Claim> = std::thread::scope(|scope| {
            let opening: Vec<_> = (0..8)
                .map(|n| {
                    let (state, path) = (&state, if n % 2 == 0 { &png } else { &spelled });
                    scope.spawn(move || state.claim(&format!("editor-{n}"), path))
                })
                .collect();
            opening.into_iter().map(|it| it.join().unwrap()).collect()
        });
        let taken = claims.iter().position(|claim| *claim == Claim::Taken);
        let label = format!("editor-{}", taken.expect("one editor opens"));
        assert_eq!(
            claims.iter().filter(|it| **it == Claim::Opening).count(),
            claims.len() - 1
        );
        state.opened(&label);
        assert_eq!(state.claim("editor-9", &png), Claim::OpenIn(label.clone()));
        state.remove(&label);
        assert_eq!(state.claim("editor-9", &png), Claim::Taken);
    }

    #[cfg(unix)]
    #[test]
    fn label_for_sees_through_a_symlinked_save_folder() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("shot.png"), b"png").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let state = EditorState::default();
        state.insert("editor-1", link.join("shot.png"));
        let canonical = fs::canonicalize(real.join("shot.png")).unwrap();
        assert_eq!(state.label_for(&canonical).as_deref(), Some("editor-1"));
    }

    fn export_png() -> Vec<u8> {
        let mut image = RgbaImage::from_pixel(3, 2, image::Rgba([200, 40, 10, 255]));
        image.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
        image.put_pixel(1, 0, image::Rgba([10, 120, 230, 128]));
        let mut out = io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn png_jpeg_and_unknown_endings_export_as_sent() {
        for name in ["a.png", "a.JPG", "a.jpeg", "a.heic", "a"] {
            assert_eq!(
                encode_export(b"bytes".to_vec(), Path::new(name)),
                Ok(b"bytes".to_vec())
            );
        }
    }

    #[test]
    fn image_formats_decode_at_the_source_size() {
        let png = export_png();
        for (name, format, keeps_alpha) in [
            ("a.webp", image::ImageFormat::WebP, true),
            ("a.TIFF", image::ImageFormat::Tiff, true),
            ("a.tif", image::ImageFormat::Tiff, true),
            ("a.gif", image::ImageFormat::Gif, false),
            ("a.Bmp", image::ImageFormat::Bmp, false),
            ("dir/.webp", image::ImageFormat::WebP, true),
            (".gif", image::ImageFormat::Gif, false),
        ] {
            let bytes = encode_export(png.clone(), Path::new(name)).unwrap();
            assert_eq!(image::guess_format(&bytes).unwrap(), format, "{name}");
            let decoded = image::load_from_memory_with_format(&bytes, format)
                .unwrap()
                .into_rgba8();
            assert_eq!(decoded.dimensions(), (3, 2), "{name}");
            if keeps_alpha {
                assert_eq!(decoded.get_pixel(0, 0)[3], 0, "{name}");
                assert_eq!(
                    *decoded.get_pixel(1, 0),
                    image::Rgba([10, 120, 230, 128]),
                    "{name}"
                );
                assert_eq!(
                    *decoded.get_pixel(2, 1),
                    image::Rgba([200, 40, 10, 255]),
                    "{name}"
                );
            } else {
                assert!(decoded.pixels().all(|pixel| pixel[3] == 255), "{name}");
            }
        }
    }

    #[test]
    fn a_capture_too_long_for_webp_says_to_pick_another_format() {
        let png = |height| {
            let mut out = io::Cursor::new(Vec::new());
            image::RgbImage::new(1, height)
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        assert!(encode_export(png(16_384), Path::new("a.webp")).is_ok());
        let refused = encode_export(png(16_385), Path::new("a.webp")).unwrap_err();
        assert!(refused.contains("1 × 16385"), "{refused}");
        assert!(refused.contains("Choose another format"), "{refused}");
        assert!(encode_export(png(16_385), Path::new("a.pdf")).is_ok());
    }

    #[test]
    fn a_tiff_export_tags_its_alpha() {
        let bytes = encode_export(export_png(), Path::new("a.tiff")).unwrap();
        let mut decoder = tiff::decoder::Decoder::new(io::Cursor::new(&bytes)).unwrap();
        assert_eq!(decoder.dimensions().unwrap(), (3, 2));
        assert_eq!(
            decoder
                .get_tag_u16_vec(tiff::tags::Tag::SamplesPerPixel)
                .unwrap(),
            [4]
        );
        assert_eq!(
            decoder
                .get_tag_u16_vec(tiff::tags::Tag::ExtraSamples)
                .unwrap(),
            [2]
        );
    }

    #[test]
    fn a_pdf_export_holds_the_image_at_its_size() {
        use std::io::Read as _;

        let mut image = image::RgbImage::from_pixel(5, 2, image::Rgb([255, 255, 255]));
        image.put_pixel(4, 1, image::Rgb([1, 2, 3]));
        let mut png = io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        assert!(
            encode_export(png.clone(), Path::new("dir/.pdf"))
                .unwrap()
                .starts_with(b"%PDF-")
        );
        let pdf = encode_export(png, Path::new("a.PDF")).unwrap();

        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 3.75 1.5]"), "{text}");
        assert!(text.contains("/Width 5 /Height 2"), "{text}");

        let find = |needle: &[u8], within: &[u8]| {
            within
                .windows(needle.len())
                .rposition(|w| w == needle)
                .unwrap()
        };
        let number = |bytes: &[u8]| -> usize {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            std::str::from_utf8(&bytes[..digits])
                .unwrap()
                .parse()
                .unwrap()
        };
        let start = pdf.windows(7).position(|w| w == b"stream\n").unwrap() + 7;
        let length = number(&pdf[find(b"/Length ", &pdf[..start]) + 8..]);
        let mut pixels = Vec::new();
        flate2::read::ZlibDecoder::new(&pdf[start..start + length])
            .read_to_end(&mut pixels)
            .unwrap();
        assert_eq!(pixels, image.into_raw());

        let table = number(&pdf[find(b"startxref\n", &pdf) + 10..]);
        let entries = std::str::from_utf8(&pdf[table..]).unwrap();
        for (n, entry) in entries.lines().skip(3).take(5).enumerate() {
            let offset: usize = entry[..10].parse().unwrap();
            assert!(
                pdf[offset..].starts_with(format!("{} 0 obj", n + 1).as_bytes()),
                "{entry}"
            );
        }
    }

    #[test]
    fn pdf_points_are_three_quarters_of_a_pixel() {
        assert_eq!(pdf_points(0), "0");
        assert_eq!(pdf_points(1), "0.75");
        assert_eq!(pdf_points(2), "1.5");
        assert_eq!(pdf_points(3), "2.25");
        assert_eq!(pdf_points(1920), "1440");
    }

    #[test]
    fn missing_sidecar_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        assert_eq!(read_annotations(&png), Ok(None));
    }

    #[test]
    fn sidecar_round_trips_beside_the_png() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        fs::write(&png, b"png").unwrap();
        let doc = json!({
            "version": 1,
            "shapes": [{"id": "a", "type": "rect", "x": 1, "y": 2, "width": 3, "height": 4}],
        });
        write_annotations(&png, &doc).unwrap();
        assert!(dir.path().join("shot.annotations.json").is_file());
        assert!(!dir.path().join("shot.annotations.tmp").exists());
        assert_eq!(read_annotations(&png), Ok(Some(doc)));
        assert_eq!(fs::read(&png).unwrap(), b"png");
    }

    #[test]
    fn pictures_that_differ_only_in_their_ending_have_edits_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let [png, jpg] = ["IMG_1.png", "IMG_1.jpg"].map(|name| dir.path().join(name));
        let blur = |x: i32| json!({"version": 1, "shapes": [{"id": "a", "type": "blur", "x": x}]});
        fs::write(&png, b"png").unwrap();
        write_annotations(&png, &blur(1)).unwrap();
        fs::write(&jpg, b"jpg").unwrap();
        assert_eq!(read_annotations(&jpg), Ok(None));
        write_annotations(&jpg, &blur(2)).unwrap();
        assert_eq!(read_annotations(&png), Ok(Some(blur(1))));
        assert_eq!(read_annotations(&jpg), Ok(Some(blur(2))));
        assert_eq!(annotation_files(&png), [annotations_path(&png)]);
        assert_eq!(
            annotation_files(&jpg),
            [dir.path().join("IMG_1.jpg.annotations.json")]
        );
        clear_annotations(&jpg).unwrap();
        assert_eq!(read_annotations(&jpg), Ok(None));
        assert_eq!(read_annotations(&png), Ok(Some(blur(1))));
    }

    #[test]
    fn edits_an_older_version_saved_are_found_from_either_picture_and_then_part() {
        let blur = |x: i32| json!({"version": 1, "shapes": [{"id": "a", "type": "blur", "x": x}]});
        for first in ["png", "jpg"] {
            let dir = tempfile::tempdir().unwrap();
            let [png, jpg] = ["IMG_1.png", "IMG_1.jpg"].map(|name| dir.path().join(name));
            let (edited, other) = match first {
                "png" => (&png, &jpg),
                _ => (&jpg, &png),
            };
            fs::write(&png, b"png").unwrap();
            fs::write(&jpg, b"jpg").unwrap();
            fs::write(annotations_path(&png), blur(1).to_string()).unwrap();
            assert_eq!(annotation_files(&png), Vec::<PathBuf>::new());
            assert_eq!(read_annotations(&png), Ok(Some(blur(1))));
            assert_eq!(read_annotations(&jpg), Ok(Some(blur(1))));
            write_annotations(edited, &blur(2)).unwrap();
            assert_eq!(read_annotations(edited), Ok(Some(blur(2))));
            assert_eq!(read_annotations(other), Ok(Some(blur(1))), "{first}");
        }
    }

    #[test]
    fn edits_an_older_version_saved_stay_away_once_cleared() {
        let blur = json!({"version": 1, "shapes": [{"id": "a", "type": "blur", "x": 1}]});
        for with_png in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let [png, jpg] = ["IMG_1.png", "IMG_1.jpg"].map(|name| dir.path().join(name));
            fs::write(&jpg, b"jpg").unwrap();
            if with_png {
                fs::write(&png, b"png").unwrap();
            }
            fs::write(annotations_path(&jpg), blur.to_string()).unwrap();
            clear_annotations(&jpg).unwrap();
            let left = read_annotations(&jpg).unwrap();
            assert!(
                left.is_none_or(|left| left["shapes"] == json!([])),
                "{with_png}"
            );
            if with_png {
                assert_eq!(read_annotations(&png), Ok(Some(blur.clone())));
            } else {
                assert!(!annotations_path(&jpg).exists());
            }
        }
    }

    #[test]
    fn clearing_removes_the_sidecar_and_its_thumbnail_and_leaves_the_png() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        fs::write(&png, b"png").unwrap();
        write_annotations(&png, &json!({"version": 1, "shapes": []})).unwrap();
        let thumb = crate::library::thumb_path(&png);
        fs::create_dir_all(thumb.parent().unwrap()).unwrap();
        fs::write(&thumb, b"edited").unwrap();
        clear_annotations(&png).unwrap();
        assert_eq!(read_annotations(&png), Ok(None));
        assert!(!thumb.exists());
        assert_eq!(fs::read(&png).unwrap(), b"png");
        assert_eq!(clear_annotations(&png), Ok(()));
    }

    #[test]
    fn unknown_versions_are_rejected() {
        assert!(validate_annotations(&json!({"version": 2, "shapes": []})).is_err());
        assert!(validate_annotations(&json!({"version": 1})).is_err());
        assert!(validate_annotations(&json!({"version": 1, "shapes": []})).is_ok());
    }

    #[test]
    fn a_corrupt_sidecar_is_an_error_not_empty() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        fs::write(dir.path().join("shot.annotations.json"), "{").unwrap();
        assert!(read_annotations(&png).is_err());
    }

    #[test]
    fn export_cannot_overwrite_the_original_or_its_sidecars() {
        let capture = Path::new("/x/originals/shot.png");
        assert!(check_export_target(capture, capture).is_err());
        assert!(
            check_export_target(capture, Path::new("/x/originals/shot.annotations.json")).is_err()
        );
        assert!(check_export_target(capture, Path::new("/x/originals/shot.meta.json")).is_err());
        assert!(check_export_target(capture, Path::new("/x/export/shot.png")).is_ok());
    }

    #[test]
    fn export_cannot_land_in_the_assets_folder() {
        let capture = Path::new("/x/originals/shot.png");
        assert!(
            check_export_target(capture, Path::new("/x/originals/shot.assets/pasted-1.png"))
                .is_err()
        );
        assert!(check_export_target(capture, Path::new("/x/originals/shot.assets.png")).is_ok());
    }

    #[test]
    fn dropped_images_are_copied_into_the_assets_folder() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("shot.png");
        let photo = dir.path().join("Before.PNG");
        fs::write(&photo, b"png").unwrap();

        let first = add_image_file(&capture, &photo).unwrap();
        let second = add_image_file(&capture, &photo).unwrap();
        assert_ne!(first, second);
        assert!(
            first.starts_with("Before-") && first.ends_with(".png"),
            "{first}"
        );
        fs::remove_file(&photo).unwrap();
        assert_eq!(read_asset(&capture, &first), Ok(b"png".to_vec()));
        assert_eq!(
            fs::read(crate::capture::assets_dir(&capture).join(&second)).unwrap(),
            b"png"
        );
    }

    #[test]
    fn only_images_are_added() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("shot.png");
        let notes = dir.path().join("notes.txt");
        fs::write(&notes, b"secret").unwrap();
        assert!(add_image_file(&capture, &notes).is_err());
        assert!(add_image_file(&capture, &dir.path().join("gone.png")).is_err());
        assert!(!crate::capture::assets_dir(&capture).exists());
    }

    #[test]
    fn pasted_images_are_saved_as_png() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("shot.png");
        let rgba = [255, 0, 0, 255].repeat(6);
        let name = add_rgba_image(&capture, &rgba, 3, 2).unwrap();
        assert!(
            name.starts_with("pasted-") && name.ends_with(".png"),
            "{name}"
        );
        let bytes = read_asset(&capture, &name).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().into_rgba8();
        assert_eq!(decoded.dimensions(), (3, 2));
        assert_eq!(decoded.get_pixel(2, 1), &image::Rgba([255, 0, 0, 255]));
        assert!(add_rgba_image(&capture, &rgba, 4, 4).is_err());
        assert!(add_rgba_image(&capture, &[], 0, 0).is_err());
    }

    #[test]
    fn assets_are_read_only_from_the_capture_assets_folder() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("shot.png");
        fs::write(&capture, b"capture").unwrap();
        fs::write(dir.path().join("other.png"), b"other").unwrap();
        let assets = crate::capture::assets_dir(&capture);
        fs::create_dir_all(assets.join("nested")).unwrap();
        fs::write(assets.join("nested").join("deep.png"), b"deep").unwrap();
        fs::write(assets.join("notes.txt"), b"secret").unwrap();

        for name in [
            "../other.png",
            "../shot.png",
            "nested/deep.png",
            "",
            ".",
            "..",
            "missing.png",
            "notes.txt",
        ] {
            assert!(read_asset(&capture, name).is_err(), "{name}");
        }
        let absolute = dir.path().join("other.png");
        assert!(read_asset(&capture, &absolute.to_string_lossy()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_asset_pointing_outside_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("shot.png");
        let secret = dir.path().join("secret.png");
        fs::write(&secret, b"secret").unwrap();
        let assets = crate::capture::assets_dir(&capture);
        fs::create_dir_all(&assets).unwrap();
        std::os::unix::fs::symlink(&secret, assets.join("link.png")).unwrap();
        assert!(read_asset(&capture, "link.png").is_err());
    }

    #[test]
    fn percent_decoding_matches_encode_uri_component() {
        assert_eq!(
            percent_decode("%2Fhome%2Fme%2FGrab-it%202026.png"),
            Ok("/home/me/Grab-it 2026.png".to_owned())
        );
        assert_eq!(percent_decode("caf%C3%A9.jpg"), Ok("café.jpg".to_owned()));
        assert!(percent_decode("%zz").is_err());
        assert!(percent_decode("%2").is_err());
    }

    #[test]
    fn backdrop_images_must_be_images() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("Beach.JPG");
        fs::write(&photo, b"jpeg").unwrap();
        assert_eq!(read_backdrop_image(&photo), Ok(b"jpeg".to_vec()));
        let notes = dir.path().join("notes.txt");
        fs::write(&notes, b"secret").unwrap();
        assert!(read_backdrop_image(&notes).is_err());
        assert!(read_backdrop_image(&dir.path().join("settings")).is_err());
        assert!(read_backdrop_image(&dir.path().join("gone.png")).is_err());
    }

    #[test]
    fn preset_images_are_copied_under_a_fresh_name() {
        let dir = tempfile::tempdir().unwrap();
        let presets = dir.path().join("data").join(BACKDROP_PRESETS_DIR);
        let photo = dir.path().join("Beach.JPG");
        fs::write(&photo, b"jpeg").unwrap();

        let first = save_preset_image(&presets, &photo).unwrap();
        let second = save_preset_image(&presets, &photo).unwrap();
        assert_ne!(first, second);
        for copy in [&first, &second] {
            assert_eq!(copy.parent(), Some(presets.as_path()));
            assert_eq!(fs::read(copy).unwrap(), b"jpeg");
            let name = copy.file_name().unwrap().to_string_lossy();
            assert!(
                name.starts_with("Beach-") && name.ends_with(".jpg"),
                "{name}"
            );
        }
        fs::remove_file(&photo).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"jpeg");
    }

    #[test]
    fn a_preset_image_already_in_the_folder_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let presets = dir.path().join(BACKDROP_PRESETS_DIR);
        let photo = dir.path().join("beach.png");
        fs::write(&photo, b"png").unwrap();
        let copy = save_preset_image(&presets, &photo).unwrap();

        assert_eq!(save_preset_image(&presets, &copy), Ok(copy.clone()));
        let spelled = presets
            .join("..")
            .join(BACKDROP_PRESETS_DIR)
            .join(copy.file_name().unwrap());
        assert_eq!(save_preset_image(&presets, &spelled), Ok(spelled));
        assert_eq!(fs::read_dir(&presets).unwrap().count(), 1);
    }

    #[test]
    fn only_images_are_copied_for_presets() {
        let dir = tempfile::tempdir().unwrap();
        let presets = dir.path().join(BACKDROP_PRESETS_DIR);
        let notes = dir.path().join("notes.txt");
        fs::write(&notes, b"secret").unwrap();
        assert!(save_preset_image(&presets, &notes).is_err());
        assert!(save_preset_image(&presets, &dir.path().join("gone.png")).is_err());
        assert!(!presets.exists());
    }

    #[test]
    fn the_scale_factor_comes_from_the_capture_meta() {
        use crate::capture::{CaptureMode, Foreground, read_meta, save_capture};
        let dir = tempfile::tempdir().unwrap();
        let image = image::RgbaImage::new(2, 2);
        let saved = save_capture(
            &crate::media::SaveDestination::flat(dir.path()),
            &image,
            CaptureMode::Region,
            &Foreground::default(),
            Some(2.0),
            chrono::Local::now(),
        )
        .unwrap();
        assert_eq!(
            read_meta(&saved.path).and_then(|meta| meta.scale_factor),
            Some(2.0)
        );
    }
}
