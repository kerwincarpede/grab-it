use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use image::RgbaImage;
use serde_json::{Value, json};
use tauri::{
    App, Manager, WebviewUrl, WebviewWindowBuilder,
    http::{HeaderMap, HeaderValue},
    ipc::{CallbackFn, InvokeBody, InvokeResponseBody},
    test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets},
    webview::InvokeRequest,
};
use tempfile::TempDir;

use crate::{
    capture::{self, ORIGINALS_DIR},
    editor::EditorState,
    keychain::MemoryKeyStore,
    library::{
        self, AiDescription, LibraryState, MAX_PAGE, THUMBNAIL_EDITED_HEADER, THUMBNAIL_ID_HEADER,
        THUMBS_DIR,
    },
    ocr::OcrLine,
    record::RECORDINGS_DIR,
    rt::WebviewWindow,
    segmentation,
    settings::{SETTINGS_FILE, Settings, SettingsStore},
};

const LABEL: &str = "ipc-test";

const APP_URL: &str = if cfg!(windows) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};

const WAIT: Duration = Duration::from_secs(10);

struct Harness {
    webview: WebviewWindow,
    app: App<MockRuntime>,
    dir: TempDir,
}

impl Harness {
    fn new() -> Self {
        Self::with_settings_file(None)
    }

    fn with_stored(stored: Value) -> Self {
        Self::with_settings_file(Some(stored))
    }

    fn with_settings_file(stored: Option<Value>) -> Self {
        let dir = TempDir::new().expect("a temporary folder");
        let settings_file = settings_file(dir.path());
        if let Some(stored) = stored {
            fs::create_dir_all(settings_file.parent().unwrap()).unwrap();
            fs::write(&settings_file, stored.to_string()).unwrap();
        }
        let store = SettingsStore::open_with_keys(
            settings_file,
            Settings::defaults(dir.path()),
            Box::new(MemoryKeyStore::default()),
        );
        let app = crate::manage_states(mock_builder())
            .manage(crate::clipboard_sound::Preference::new(
                store.get().copy_sound,
                store.get().copy_sound_volume,
            ))
            .manage(Mutex::new(store))
            .manage(library::open_for_app(&dir.path().join("data")))
            .manage(segmentation::SegmentationState::new(
                Path::new(env!("CARGO_MANIFEST_DIR")).join(segmentation::MODELS_DIR),
            ))
            .invoke_handler(crate::invoke_handler())
            .build(mock_context(noop_assets()))
            .expect("the app builds on the mock runtime");
        let webview = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::default())
            .build()
            .expect("a mock webview");
        Self { webview, app, dir }
    }

    fn default_save_folder(&self) -> PathBuf {
        Settings::defaults(self.dir.path()).save_folder
    }

    fn settings_file(&self) -> PathBuf {
        settings_file(self.dir.path())
    }

    fn saved(&self) -> Value {
        let text = fs::read_to_string(self.settings_file()).expect("the settings file");
        serde_json::from_str(&text).expect("valid JSON in the settings file")
    }

    fn break_saving(&self) {
        let folder = self.settings_file().parent().unwrap().to_owned();
        if folder.exists() {
            fs::remove_dir_all(&folder).unwrap();
        }
        fs::write(&folder, "not a folder").unwrap();
    }

    fn call(
        &self,
        cmd: &str,
        body: InvokeBody,
        headers: HeaderMap,
    ) -> Result<InvokeResponseBody, Value> {
        let request = InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: APP_URL.parse().unwrap(),
            body,
            headers,
            invoke_key: INVOKE_KEY.into(),
        };
        get_ipc_response(&self.webview, request)
    }

    fn invoke(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        self.call(cmd, InvokeBody::Json(args), HeaderMap::new())
            .map(|body| body.deserialize::<Value>().expect("a JSON reply"))
    }

    fn invoke_raw(&self, cmd: &str, bytes: Vec<u8>, headers: HeaderMap) -> Result<Value, Value> {
        self.call(cmd, InvokeBody::Raw(bytes), headers)
            .map(|body| body.deserialize::<Value>().expect("a JSON reply"))
    }

    fn bytes(&self, cmd: &str, args: Value) -> Vec<u8> {
        match self.call(cmd, InvokeBody::Json(args), HeaderMap::new()) {
            Ok(InvokeResponseBody::Raw(bytes)) => bytes,
            Ok(InvokeResponseBody::Json(json)) => {
                panic!("{cmd} sent JSON instead of bytes: {json}")
            }
            Err(err) => panic!("{cmd} failed: {err}"),
        }
    }

    fn ok(&self, cmd: &str, args: Value) -> Value {
        self.invoke(cmd, args)
            .unwrap_or_else(|err| panic!("{cmd} failed: {err}"))
    }

    fn err(&self, cmd: &str, args: Value) -> String {
        match self.invoke(cmd, args) {
            Ok(reply) => panic!("{cmd} succeeded with {reply}"),
            Err(Value::String(message)) => message,
            Err(other) => panic!("{cmd} failed without a message: {other}"),
        }
    }

    fn settings(&self) -> Value {
        self.ok("get_settings", json!({}))
    }

    fn open_recording(&self, source: &str) -> PathBuf {
        let recordings = self.default_save_folder().join(RECORDINGS_DIR);
        let video = recordings.join(source);
        fs::create_dir_all(video.parent().unwrap()).unwrap();
        fs::write(&video, b"video bytes").unwrap();
        self.app
            .state::<crate::recording_editor::RecordingEditorState>()
            .register(LABEL, &video, &recordings)
            .unwrap();
        video
    }

    fn library_total(&self) -> u32 {
        self.app
            .state::<LibraryState>()
            .lock()
            .list(0, MAX_PAGE)
            .expect("the Library lists")
            .total
    }
}

fn settings_file(dir: &Path) -> PathBuf {
    dir.join("config").join(SETTINGS_FILE)
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn seed_capture(save_folder: &Path, name: &str) {
    let originals = save_folder.join(ORIGINALS_DIR);
    fs::create_dir_all(&originals).unwrap();
    RgbaImage::new(8, 6).save(originals.join(name)).unwrap();
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("a JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

fn assert_invalid_arg(message: &str, cmd: &str, arg: &str) {
    assert!(
        message.contains(cmd) && message.contains(arg),
        "expected an invalid `{arg}` for {cmd}, got: {message}"
    );
}

#[test]
fn get_settings_returns_the_settings_shape() {
    let h = Harness::new();
    let settings = h.settings();
    assert_eq!(
        keys(&settings),
        [
            "afterCapture",
            "agentAccess",
            "ai",
            "appearance",
            "copySound",
            "copySoundVolume",
            "copyToClipboard",
            "editor",
            "hotkeys",
            "permissions",
            "recording",
            "regionToolbar",
            "retention",
            "saveFolder",
            "saveLayout",
            "showInDock",
            "toolbarTick",
            "updateChannel",
        ]
    );
    assert_eq!(
        settings["saveFolder"],
        json!(h.default_save_folder().to_string_lossy())
    );
    assert_eq!(settings["afterCapture"], "quickAccess");
    assert_eq!(settings["copyToClipboard"], true);
    assert_eq!(settings["copySound"], true);
    assert_eq!(settings["copySoundVolume"], 50);
    assert_eq!(settings["ai"]["enabled"], false);
    assert_eq!(settings["updateChannel"], "stable");
    assert_eq!(
        keys(&settings["hotkeys"]),
        [
            "allInOne",
            "colour",
            "library",
            "record",
            "recordPause",
            "recordStop",
            "region",
            "screen",
            "scroll",
            "steps",
            "text",
            "window",
        ]
    );
    assert_eq!(
        keys(&settings["appearance"]),
        ["hubScale", "popupCorner", "popupSeconds", "textScale"]
    );
    assert_eq!(settings["appearance"]["textScale"], 110);
    assert_eq!(settings["recording"]["format"], "mp4");
    assert_eq!(settings["recording"]["fps"], 30);
    assert_eq!(
        settings["retention"],
        json!({ "image": null, "gif": null, "video": null, "removal": "trash" })
    );
    assert_eq!(settings["editor"], json!({}));
    assert!(!h.settings_file().exists());
}

#[test]
fn get_settings_reads_the_settings_file() {
    let h = Harness::with_stored(json!({
        "afterCapture": "editor",
        "agentAccess": true,
        "appearance": { "textScale": 125 },
    }));
    let settings = h.settings();
    assert_eq!(settings["afterCapture"], "editor");
    assert_eq!(settings["agentAccess"], true);
    assert_eq!(settings["appearance"]["textScale"], 125);
    assert_eq!(settings["appearance"]["popupSeconds"], 8);
    assert_eq!(
        settings["saveLayout"],
        json!({ "byMonth": false, "includeAppName": false })
    );
}

#[test]
fn set_save_layout_saves_both_options_without_changing_the_folder() {
    let h = Harness::new();
    let layout = json!({ "byMonth": true, "includeAppName": true });
    let folder = h.settings()["saveFolder"].clone();
    let updated = h.ok("set_save_layout", json!({ "layout": layout }));
    assert_eq!(updated["saveFolder"], folder);
    assert_eq!(updated["saveLayout"], layout);
    assert_eq!(h.settings()["saveLayout"], layout);
    assert_eq!(h.saved()["saveLayout"], layout);
}

#[test]
fn recording_editor_uses_the_opened_recordings_root_for_streams_and_sources() {
    use crate::recording_editor::{RecordingEditorState, serve_video};
    use tauri::http::{Request, StatusCode, header};
    let h = Harness::new();
    let recordings = h
        .dir
        .path()
        .join("earlier save folder")
        .join(RECORDINGS_DIR);
    let own = recordings.join("2026-03").join("same.mp4");
    let other = recordings.join("2026-04").join("same.mp4");
    let flat = recordings.join("legacy.mp4");
    let outside = h
        .default_save_folder()
        .join(RECORDINGS_DIR)
        .join("outside.mp4");
    for path in [&own, &other, &flat, &outside] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"video bytes").unwrap();
    }
    h.app
        .state::<RecordingEditorState>()
        .register(LABEL, &own, &h.default_save_folder().join(RECORDINGS_DIR))
        .unwrap();

    let info = h.ok("recording_info", json!({}));
    assert_eq!(info["fileName"], "same.mp4");
    assert_eq!(info["source"], "2026-03/same.mp4");
    assert_eq!(info["audio"], json!(["mixed"]));
    assert_eq!(info["separateMicrophone"], false);
    assert_eq!(
        info["recordingsFolder"],
        json!(fs::canonicalize(&recordings).unwrap())
    );
    let chosen = h.ok("recording_pick_source", json!({ "path": other }));
    assert_eq!(chosen["source"], "2026-04/same.mp4");
    let clip = h.ok(
        "recording_source",
        json!({ "fileName": "2026-04/same.mp4" }),
    );
    assert_eq!(clip, chosen);
    let legacy = h.ok("recording_source", json!({ "fileName": "legacy.mp4" }));
    assert_eq!(legacy["source"], "legacy.mp4");
    assert!(
        h.err("recording_pick_source", json!({ "path": outside }))
            .contains("Only recordings")
    );

    let request_for = |path: &Path| {
        use std::fmt::Write;
        let mut url = String::from("/");
        for byte in path.to_string_lossy().bytes() {
            write!(url, "%{byte:02X}").unwrap();
        }
        Request::get(url)
            .header(header::RANGE, "bytes=1-3")
            .body(Vec::new())
            .unwrap()
    };
    let response = serve_video(h.app.handle(), LABEL, &request_for(&other));
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.body(), b"ide");
    assert_eq!(
        serve_video(h.app.handle(), LABEL, &request_for(&outside)).status(),
        StatusCode::FORBIDDEN,
    );
    assert_eq!(
        serve_video(h.app.handle(), "unrelated", &request_for(&own)).status(),
        StatusCode::FORBIDDEN,
    );
}

#[test]
fn recording_pauses_takes_a_threshold_within_its_range() {
    let h = Harness::new();
    h.open_recording("2026-03/talk.mp4");

    assert_invalid_arg(
        &h.err(
            "recording_pauses",
            json!({ "fileName": "2026-03/talk.mp4" }),
        ),
        "recording_pauses",
        "noiseDb",
    );
    for outside in [-61, -19] {
        assert_eq!(
            h.err(
                "recording_pauses",
                json!({ "fileName": "2026-03/talk.mp4", "noiseDb": outside })
            ),
            "the pause threshold must be from -60 to -20 dB"
        );
    }
    for within in [-60, -40, -20] {
        assert!(
            h.err(
                "recording_pauses",
                json!({ "fileName": "2026-03/talk.mp4", "noiseDb": within })
            )
            .contains("ffmpeg is not ready"),
        );
    }
}

#[test]
fn recording_transcript_reads_the_sidecar_of_a_source_in_the_recordings_folder() {
    use crate::recording_editor::RecordingEditorState;
    use crate::transcribe::{MODEL_NAME, transcript_path};
    let h = Harness::new();
    let recordings = h.default_save_folder().join(RECORDINGS_DIR);
    let own = recordings.join("2026-03").join("talk.mp4");
    let other = recordings.join("2026-04").join("other.mp4");
    for path in [&own, &other] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"video bytes").unwrap();
    }
    h.app
        .state::<RecordingEditorState>()
        .register(LABEL, &own, &recordings)
        .unwrap();

    assert_eq!(
        h.ok(
            "recording_transcript",
            json!({ "source": "2026-04/other.mp4" })
        ),
        Value::Null
    );
    let transcript = json!({
        "version": 1,
        "model": MODEL_NAME,
        "language": "en",
        "segments": [{
            "startMs": 0,
            "endMs": 1200,
            "text": "Hello there",
            "words": [
                { "text": "Hello", "startMs": 0, "endMs": 500 },
                { "text": "there", "startMs": 500, "endMs": 1200 },
            ],
        }],
    });
    fs::write(transcript_path(&other), transcript.to_string()).unwrap();
    assert_eq!(
        h.ok(
            "recording_transcript",
            json!({ "source": "2026-04/other.mp4" })
        ),
        transcript
    );
    assert!(
        !h.err(
            "recording_transcript",
            json!({ "source": "../outside.mp4" })
        )
        .is_empty()
    );
    assert_invalid_arg(
        &h.err("recording_transcript", json!({})),
        "recording_transcript",
        "source",
    );

    let model = h.ok("recording_transcribe_model", json!({}));
    assert!(model["downloaded"].is_boolean());
    assert_eq!(model["bytes"], crate::transcribe::model_bytes());
    assert_eq!(h.ok("recording_transcribe_cancel", json!({})), Value::Null);
}

#[test]
fn recording_transcribe_refuses_sources_it_cannot_resolve() {
    let h = Harness::new();
    assert_eq!(
        h.err("recording_transcribe", json!({ "source": "talk.mp4" })),
        "this window is not an editor"
    );
    h.open_recording("2026-03/talk.mp4");
    let outside = h.default_save_folder().join("outside.mp4");
    fs::write(&outside, b"video bytes").unwrap();
    assert_eq!(
        h.err(
            "recording_transcribe",
            json!({ "source": "../outside.mp4" })
        ),
        "../outside.mp4 is not a recording in the recordings folder"
    );
    assert_eq!(
        h.err(
            "recording_transcribe",
            json!({ "source": "2026-03/gone.mp4" })
        ),
        "2026-03/gone.mp4 is not a recording in the recordings folder"
    );
    assert_invalid_arg(
        &h.err("recording_transcribe", json!({})),
        "recording_transcribe",
        "source",
    );
    assert!(!crate::transcribe::transcript_path(&outside).exists());
    assert!(
        h.app
            .state::<crate::transcribe::TranscribeState>()
            .begin(LABEL, &outside)
            .is_ok()
    );
}

#[test]
fn recording_save_subtitles_writes_srt_or_webvtt_by_extension_from_an_editor() {
    let h = Harness::new();
    let out = h.default_save_folder();
    let cues = json!([{ "startMs": 1500, "endMs": 2500, "text": "Hello" }]);

    assert!(
        !h.err(
            "recording_save_subtitles",
            json!({ "path": out.join("talk.srt"), "cues": cues })
        )
        .is_empty()
    );
    h.open_recording("2026-03/talk.mp4");

    assert_eq!(
        h.ok(
            "recording_save_subtitles",
            json!({ "path": out.join("talk.srt"), "cues": cues })
        ),
        Value::Null
    );
    assert_eq!(
        fs::read_to_string(out.join("talk.srt")).unwrap(),
        "1\n00:00:01,500 --> 00:00:02,500\nHello\n\n"
    );
    h.ok(
        "recording_save_subtitles",
        json!({ "path": out.join("talk.vtt"), "cues": cues }),
    );
    assert_eq!(
        fs::read_to_string(out.join("talk.vtt")).unwrap(),
        "WEBVTT\n\n00:00:01.500 --> 00:00:02.500\nHello\n\n"
    );
    assert!(
        !h.err(
            "recording_save_subtitles",
            json!({ "path": out.join("talk.txt"), "cues": cues })
        )
        .is_empty()
    );
    assert!(!out.join("talk.txt").exists());
    assert!(
        h.err(
            "recording_save_subtitles",
            json!({ "path": "relative.srt", "cues": cues })
        )
        .contains("absolute path")
    );
    assert_invalid_arg(
        &h.err(
            "recording_save_subtitles",
            json!({ "path": out.join("talk.srt") }),
        ),
        "recording_save_subtitles",
        "cues",
    );
}

#[test]
fn recording_save_edits_keeps_the_edits_beside_the_video() {
    let h = Harness::new();
    let edits = json!({ "version": 1, "trim": { "startMs": 1000, "endMs": 4000 } });
    assert_eq!(
        h.err("recording_save_edits", json!({ "edits": edits })),
        "this window is not an editor"
    );

    let video = h.open_recording("2026-03/talk.mp4");
    assert_eq!(h.ok("recording_info", json!({}))["edits"], Value::Null);
    h.ok("recording_save_edits", json!({ "edits": edits }));
    assert_eq!(h.ok("recording_info", json!({}))["edits"], edits);

    assert_eq!(
        h.err(
            "recording_save_edits",
            json!({ "edits": { "version": 99 } })
        ),
        "unsupported edits version 99"
    );
    assert_eq!(h.ok("recording_info", json!({}))["edits"], edits);
    assert_eq!(fs::read(&video).unwrap(), b"video bytes");
}

#[test]
fn a_guide_is_read_reordered_and_exported() {
    let _alone = crate::steps::alone_with_no_open_guide();
    use base64::prelude::{BASE64_STANDARD, Engine};
    let h = Harness::new();
    assert_eq!(h.err("guide_info", json!({})), "no guide is open");

    let folder = h.default_save_folder();
    let captures = ["a.png", "b.png"].map(|name| {
        seed_capture(&folder, name);
        format!("{ORIGINALS_DIR}/{name}")
    });
    for (index, capture) in captures.iter().enumerate() {
        let badge = crate::steps::step_annotations(4.0, 3.0, 2.0, index + 1);
        crate::editor::write_annotations(&folder.join(capture), &badge).unwrap();
    }
    let step = |capture: &str, description: &str| json!({ "capture": capture, "description": description });
    let guide = folder.join("guides").join("Setup.guide.json");
    fs::create_dir_all(guide.parent().unwrap()).unwrap();
    let steps = json!([
        step(&captures[0], "Open the menu"),
        step(&captures[1], "Click Save"),
        step("originals/gone.png", "Close"),
    ]);
    fs::write(&guide, json!({ "version": 1, "steps": steps }).to_string()).unwrap();
    crate::steps::show_guide(h.app.handle(), &guide).unwrap();

    let info = h.ok("guide_info", json!({}));
    assert_eq!(info["title"], "Setup");
    assert_eq!(info["steps"][1]["description"], "Click Save");
    assert_eq!(
        info["steps"][1]["saved"]["annotations"]["shapes"][0]["number"],
        2
    );
    assert_eq!(info["steps"][1]["exists"], true);
    assert_eq!(info["steps"][2]["exists"], false);
    assert_eq!(info["steps"][2]["error"], Value::Null);

    let sidecar = crate::capture::annotations_path(&folder.join(&captures[1]));
    let kept = fs::read(&sidecar).unwrap();
    fs::write(&sidecar, "{ damaged").unwrap();
    let damaged = h.ok("guide_info", json!({}))["steps"][1].clone();
    assert_eq!(damaged["saved"], Value::Null);
    assert!(
        damaged["error"]
            .as_str()
            .unwrap()
            .contains("could not parse")
    );
    fs::write(&sidecar, kept).unwrap();

    let logo = crate::capture::assets_dir(&folder.join(&captures[0])).join("logo.png");
    fs::create_dir_all(logo.parent().unwrap()).unwrap();
    fs::copy(folder.join(&captures[1]), &logo).unwrap();
    let asset = |name: &str| json!({ "capture": captures[0], "name": name });
    assert_eq!(
        h.bytes("guide_asset_image", asset("logo.png")),
        fs::read(&logo).unwrap()
    );
    assert_eq!(
        h.err("guide_asset_image", asset("../b.png")),
        "not an image added to this capture"
    );

    let png = h.bytes("guide_image", json!({ "capture": captures[0] }));
    assert_eq!(png, fs::read(folder.join(&captures[0])).unwrap());
    assert_eq!(
        h.err("guide_image", json!({ "capture": "../secret.png" })),
        "`../secret.png` is not a capture in the save folder"
    );

    h.ok(
        "guide_save",
        json!({ "steps": [step(&captures[1], "Click Save"), step(&captures[0], "Open the menu")] }),
    );
    let info = h.ok("guide_info", json!({}));
    assert_eq!(info["steps"].as_array().unwrap().len(), 2);
    for (index, capture) in [&captures[1], &captures[0]].into_iter().enumerate() {
        assert_eq!(info["steps"][index]["capture"], json!(capture));
        assert_eq!(
            info["steps"][index]["saved"]["annotations"]["shapes"][0]["number"],
            index + 1
        );
    }

    let export = |format: &str, png: &str, to: &Path| json!({ "format": format, "path": to, "steps": [{ "description": "Click Save", "png": png }] });
    let html = h.dir.path().join("setup.html");
    let image = BASE64_STANDARD.encode(&png);
    h.ok("guide_export", export("html", &image, &html));
    let written = fs::read_to_string(&html).unwrap();
    assert!(written.contains("Setup") && written.contains("Click Save"));
    let bad = h.dir.path().join("bad.html");
    assert!(
        h.err("guide_export", export("html", "not base64!", &bad))
            .contains("a step's image is not valid")
    );
    assert!(!bad.exists());
}

#[test]
fn a_guide_keeps_its_pictures_through_a_rename_and_a_new_save_folder() {
    let _alone = crate::steps::alone_with_no_open_guide();
    let h = Harness::new();
    let seeded = h.seed();
    let folder = seeded.folder.clone();
    let capture = format!("{ORIGINALS_DIR}/invoice.png");
    let guide = folder.join("guides").join("Setup.guide.json");
    fs::create_dir_all(guide.parent().unwrap()).unwrap();
    let steps = json!([{ "capture": capture, "description": "Open the menu" }]);
    fs::write(&guide, json!({ "version": 1, "steps": steps }).to_string()).unwrap();
    crate::steps::show_guide(h.app.handle(), &guide).unwrap();

    h.ok(
        "library_rename",
        json!({ "id": seeded.invoice, "name": "b" }),
    );
    let info = h.ok("guide_info", json!({}));
    assert_eq!(info["steps"][0]["exists"], true);
    let renamed = format!("{ORIGINALS_DIR}/b.png");
    assert_eq!(info["steps"][0]["capture"], renamed);
    h.bytes("guide_image", json!({ "capture": capture }));
    h.ok("guide_save", json!({ "steps": steps }));
    let info = h.ok("guide_info", json!({}));
    assert_eq!(info["steps"][0]["capture"], renamed);

    let elsewhere = h.dir.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    h.ok("set_save_folder", json!({ "path": elsewhere }));
    assert_eq!(h.ok("guide_info", json!({}))["steps"][0]["exists"], true);
    h.bytes("guide_image", json!({ "capture": renamed }));
}

#[cfg(unix)]
#[test]
fn an_open_guide_follows_a_rename_when_its_folder_is_a_link() {
    let _alone = crate::steps::alone_with_no_open_guide();
    let h = Harness::new();
    let seeded = h.seed();
    let link = h.dir.path().join("link");
    std::os::unix::fs::symlink(&seeded.folder, &link).unwrap();
    let capture = format!("{ORIGINALS_DIR}/invoice.png");
    let guide = link.join("guides").join("Setup.guide.json");
    fs::create_dir_all(guide.parent().unwrap()).unwrap();
    let steps = json!([{ "capture": capture, "description": "Open the menu" }]);
    fs::write(&guide, json!({ "version": 1, "steps": steps }).to_string()).unwrap();
    h.ok("set_save_folder", json!({ "path": link }));
    crate::steps::show_guide(h.app.handle(), &guide).unwrap();

    h.ok(
        "library_rename",
        json!({ "id": seeded.invoice, "name": "b" }),
    );
    h.bytes("guide_image", json!({ "capture": capture }));
    h.ok("guide_save", json!({ "steps": steps }));
    assert_eq!(
        h.ok("guide_info", json!({}))["steps"][0]["capture"],
        format!("{ORIGINALS_DIR}/b.png")
    );
}

#[test]
fn an_open_editor_cannot_put_back_a_guides_old_numbers() {
    let h = Harness::new();
    let capture = h.seed().invoice_path();
    h.app.state::<EditorState>().insert(LABEL, capture.clone());
    let badge = |number: usize| crate::steps::step_annotations(4.0, 3.0, 2.0, number);
    crate::editor::write_annotations(&capture, &badge(1)).unwrap();
    let mut edited = badge(3);
    edited["shapes"][0]["x"] = json!(9.0);
    edited["shapes"].as_array_mut().unwrap().push(
        json!({ "id": "new", "type": "step", "x": 1, "y": 1, "radius": 9, "color": "#000000" }),
    );
    h.ok("editor_save_annotations", json!({ "annotations": edited }));
    let saved = crate::editor::read_annotations(&capture).unwrap().unwrap();
    assert_eq!(saved["shapes"][0]["number"], 1);
    assert_eq!(saved["shapes"][0]["x"], 9.0);
    assert!(saved["shapes"][1].get("number").is_none());
}

#[test]
fn set_save_folder_saves_and_rescans_the_new_folder() {
    let h = Harness::new();
    let folder = h.dir.path().join("elsewhere");
    seed_capture(&folder, "seed.png");
    assert_eq!(h.library_total(), 0);

    let settings = h.ok(
        "set_save_folder",
        json!({ "path": folder.to_string_lossy() }),
    );
    assert_eq!(settings["saveFolder"], json!(folder.to_string_lossy()));
    assert_eq!(h.settings()["saveFolder"], settings["saveFolder"]);
    assert_eq!(h.saved()["saveFolder"], settings["saveFolder"]);
    wait_for("the rescan to add the capture", || h.library_total() == 1);
}

#[test]
fn set_save_folder_creates_a_missing_folder() {
    let h = Harness::new();
    let old = h.dir.path().join("old");
    seed_capture(&old, "seed.png");
    h.app
        .state::<LibraryState>()
        .rescan(&old, None)
        .expect("the old folder rescans");
    assert_eq!(h.library_total(), 1);
    fs::remove_file(old.join(ORIGINALS_DIR).join("seed.png")).unwrap();

    let folder = h.dir.path().join("new").join("captures");
    h.ok(
        "set_save_folder",
        json!({ "path": folder.to_string_lossy() }),
    );
    assert!(folder.is_dir());
    wait_for("the rescan to drop the missing capture", || {
        h.library_total() == 0
    });
}

#[test]
fn set_save_folder_refuses_an_invalid_folder() {
    let h = Harness::new();
    assert_eq!(
        h.err("set_save_folder", json!({ "path": "  " })),
        "Choose a save folder."
    );
    assert_eq!(
        h.err("set_save_folder", json!({ "path": "relative/captures" })),
        "The save folder must be a full path, not `relative/captures`."
    );
    assert_invalid_arg(
        &h.err("set_save_folder", json!({})),
        "set_save_folder",
        "path",
    );
    assert_eq!(
        h.settings()["saveFolder"],
        json!(h.default_save_folder().to_string_lossy())
    );
    assert!(!h.settings_file().exists());
}

#[test]
fn set_save_folder_reports_a_failed_save() {
    let h = Harness::new();
    h.break_saving();
    let folder = h.dir.path().join("elsewhere");
    let message = h.err(
        "set_save_folder",
        json!({ "path": folder.to_string_lossy() }),
    );
    assert!(!message.is_empty());
    assert_eq!(
        h.settings()["saveFolder"],
        json!(h.default_save_folder().to_string_lossy())
    );
}

#[test]
fn copy_sound_defaults_on_and_saves_independently() {
    let h = Harness::with_stored(json!({
        "copyToClipboard": false,
        "afterCapture": "editor",
        "agentAccess": true,
    }));
    let preference = h.app.state::<crate::clipboard_sound::Preference>();
    let mut expected = h.settings();
    assert_eq!(expected["copySound"], true);
    assert_eq!(expected["copySoundVolume"], 50);
    assert!(preference.enabled());
    assert_eq!(preference.volume(), 50);
    expected["copySound"] = json!(false);
    assert_eq!(
        h.ok("set_copy_sound", json!({ "enabled": false })),
        expected
    );
    let saved = h.saved();
    assert_eq!(saved["copySound"], false);
    assert!(!preference.enabled());

    h.break_saving();
    assert!(
        !h.err("set_copy_sound", json!({ "enabled": true }))
            .is_empty()
    );
    assert!(!preference.enabled());

    let reloaded = Harness::with_stored(saved);
    assert_eq!(reloaded.settings()["copySound"], false);
    assert!(
        !reloaded
            .app
            .state::<crate::clipboard_sound::Preference>()
            .enabled()
    );
    assert_eq!(
        reloaded.ok("set_copy_sound", json!({ "enabled": true }))["copySound"],
        true,
    );
    assert_eq!(reloaded.saved()["copySound"], true);
    assert_eq!(reloaded.saved()["copyToClipboard"], false);
    assert_eq!(reloaded.saved()["afterCapture"], "editor");
    assert_eq!(reloaded.saved()["agentAccess"], true);
}

#[test]
fn copy_sound_volume_is_clamped_saved_and_held_beside_the_flag() {
    let h = Harness::with_stored(json!({ "copySound": false, "copySoundVolume": 80 }));
    let preference = h.app.state::<crate::clipboard_sound::Preference>();
    assert_eq!(h.settings()["copySoundVolume"], 80);
    assert_eq!(preference.volume(), 80);

    let mut expected = h.settings();
    expected["copySoundVolume"] = json!(35);
    assert_eq!(
        h.ok("set_copy_sound_volume", json!({ "volume": 35 })),
        expected
    );
    assert_eq!(h.saved()["copySoundVolume"], 35);
    assert_eq!(h.saved()["copySound"], false);
    assert_eq!(preference.volume(), 35);
    assert!(!preference.enabled());

    assert_eq!(
        h.ok("set_copy_sound_volume", json!({ "volume": 400 }))["copySoundVolume"],
        100
    );
    assert_eq!(preference.volume(), 100);
    assert_invalid_arg(
        &h.err("set_copy_sound_volume", json!({ "volume": -1 })),
        "set_copy_sound_volume",
        "volume",
    );
    assert_eq!(preference.volume(), 100);

    h.break_saving();
    assert!(
        !h.err("set_copy_sound_volume", json!({ "volume": 10 }))
            .is_empty()
    );
    assert_eq!(preference.volume(), 100);
}

#[test]
fn previewing_at_zero_volume_plays_nothing() {
    let h = Harness::with_stored(json!({ "copySoundVolume": 0 }));
    assert_eq!(h.ok("preview_copy_sound", json!({})), Value::Null);
    let app = h.app.handle();
    crate::record::mark_test_recording(app, None);
    assert_eq!(
        h.err("preview_copy_sound", json!({})),
        "The copy sound is unavailable while recording.",
    );
}

#[test]
fn preview_and_pending_copy_sounds_are_suppressed_during_recording_and_pause() {
    for paused_at in [None, Some(1)] {
        let h = Harness::new();
        let app = h.app.handle();
        let before_start = crate::record::playback_ticket(app).unwrap();
        crate::record::mark_test_recording(app, paused_at);
        assert!(crate::record::playback_ticket(app).is_none());
        assert!(!crate::record::playback_current(app, before_start));
        assert_eq!(
            h.err("preview_copy_sound", json!({})),
            "The copy sound is unavailable while recording.",
        );
    }
}

#[test]
fn recording_start_cancels_an_output_drain() {
    let h = Harness::new();
    let app = h.app.handle();
    let ticket = crate::record::playback_ticket(app).unwrap();
    let (begin, started) = std::sync::mpsc::channel();
    let (finish, ended) = std::sync::mpsc::channel();

    std::thread::scope(|scope| {
        scope.spawn(move || {
            begin.send(()).unwrap();
            let played = crate::record::wait_for_playback(app, ticket, Duration::from_secs(10));
            finish.send(played).unwrap();
        });
        started.recv().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(ended.try_recv().is_err(), "the drain must still be waiting");
        let woken = Instant::now();
        crate::record::mark_test_recording(app, None);
        assert!(!ended.recv_timeout(Duration::from_secs(3)).unwrap());
        assert!(woken.elapsed() < Duration::from_secs(1));
    });
}

#[test]
fn set_preferences_without_ai_keeps_the_ai_settings() {
    let h = Harness::new();
    let before = h.settings()["ai"].clone();
    let settings = h.ok(
        "set_preferences",
        json!({ "preferences": { "afterCapture": "nothing", "copyToClipboard": false } }),
    );
    assert_eq!(settings["afterCapture"], "nothing");
    assert_eq!(settings["copyToClipboard"], false);
    assert_eq!(settings["ai"], before);
    let saved = h.saved();
    assert_eq!(saved["afterCapture"], "nothing");
    assert_eq!(saved["copyToClipboard"], false);
    assert_eq!(saved["ai"]["enabled"], false);
}

#[test]
fn set_preferences_saves_ai_settings_left_off() {
    let h = Harness::new();
    let settings = h.ok(
        "set_preferences",
        json!({ "preferences": {
            "afterCapture": "editor",
            "copyToClipboard": true,
            "ai": {
                "enabled": false,
                "provider": "endpoint",
                "endpoint": "http://localhost:1234/v1/",
                "model": "  vision  ",
            },
        } }),
    );
    let ai = &settings["ai"];
    assert_eq!(ai["enabled"], false);
    assert_eq!(ai["endpoint"], "http://localhost:1234/v1");
    assert_eq!(ai["model"], "vision");
    assert_eq!(h.saved()["ai"]["endpoint"], "http://localhost:1234/v1");
}

#[test]
fn saving_only_new_captures_counts_for_what_is_found_later() {
    let h = Harness::new();
    let found_after_saving = |new_only: bool, second: i64| {
        h.ok(
            "set_preferences",
            json!({ "preferences": {
                "afterCapture": "editor",
                "copyToClipboard": true,
                "ai": {
                    "enabled": true,
                    "provider": "endpoint",
                    "endpoint": "http://127.0.0.1:9",
                    "model": "vision",
                    "newCapturesOnly": new_only,
                },
            } }),
        );
        let folder = h.default_save_folder().join(second.to_string());
        let shot = capture::save_capture(
            &crate::media::SaveDestination::flat(&folder),
            &RgbaImage::new(4, 4),
            capture::CaptureMode::Region,
            &capture::Foreground::default(),
            None,
            chrono::Local::now() - chrono::Duration::days(900 + second),
        )
        .unwrap();
        let state = h.app.state::<LibraryState>();
        state.rescan(&folder, None).unwrap();
        let library = state.lock();
        let id = library.id_for_path(&shot.path).unwrap().unwrap();
        library.ai_state(id).unwrap()
    };
    assert_eq!(found_after_saving(true, 1), 3, "skipped");
    assert_eq!(found_after_saving(false, 2), 0, "waiting");
}

#[test]
fn set_preferences_refuses_invalid_preferences() {
    let h = Harness::new();
    assert_eq!(
        h.err(
            "set_preferences",
            json!({ "preferences": {
                "afterCapture": "editor",
                "copyToClipboard": true,
                "ai": { "enabled": true, "provider": "endpoint", "endpoint": "ftp://x", "model": "m" },
            } }),
        ),
        "The AI endpoint must start with http:// or https://, not `ftp://x`."
    );
    assert_eq!(
        h.err(
            "set_preferences",
            json!({ "preferences": {
                "afterCapture": "editor",
                "copyToClipboard": true,
                "ai": { "enabled": true, "provider": "endpoint", "endpoint": "http://x", "model": " " },
            } }),
        ),
        "Choose an AI model."
    );
    assert_invalid_arg(
        &h.err(
            "set_preferences",
            json!({ "preferences": { "afterCapture": "sideways", "copyToClipboard": true } }),
        ),
        "set_preferences",
        "preferences",
    );
    let settings = h.settings();
    assert_eq!(settings["afterCapture"], "quickAccess");
    assert_eq!(settings["ai"]["enabled"], false);
    assert!(!h.settings_file().exists());
}

#[test]
fn set_appearance_saves_within_the_limits() {
    let h = Harness::new();
    let settings = h.ok(
        "set_appearance",
        json!({ "appearance": {
            "textScale": 200,
            "hubScale": 10,
            "popupCorner": "topLeft",
            "popupSeconds": 600,
        } }),
    );
    assert_eq!(
        settings["appearance"],
        json!({ "textScale": 130, "hubScale": 85, "popupCorner": "topLeft", "popupSeconds": 60 })
    );
    assert_eq!(h.saved()["appearance"], settings["appearance"]);
    assert_eq!(h.settings()["appearance"], settings["appearance"]);
}

#[test]
fn set_appearance_refuses_an_unknown_corner() {
    let h = Harness::new();
    assert_invalid_arg(
        &h.err(
            "set_appearance",
            json!({ "appearance": { "popupCorner": "middle" } }),
        ),
        "set_appearance",
        "appearance",
    );
    h.break_saving();
    assert!(
        !h.err(
            "set_appearance",
            json!({ "appearance": { "textScale": 90 } })
        )
        .is_empty()
    );
    assert_eq!(h.settings()["appearance"]["textScale"], 110);
}

#[test]
fn step_text_size_steps_and_resets() {
    let h = Harness::new();
    let bigger = h.ok("step_text_size", json!({ "step": "bigger" }));
    assert_eq!(bigger["appearance"]["textScale"], 115);
    assert_eq!(h.saved()["appearance"]["textScale"], 115);
    let smaller = h.ok("step_text_size", json!({ "step": "smaller" }));
    assert_eq!(smaller["appearance"]["textScale"], 110);
    h.ok("step_text_size", json!({ "step": "smaller" }));
    let reset = h.ok("step_text_size", json!({ "step": "reset" }));
    assert_eq!(reset["appearance"]["textScale"], 110);
    assert_eq!(h.saved()["appearance"]["textScale"], 110);
}

#[test]
fn step_text_size_stops_at_the_largest_size() {
    let h = Harness::new();
    h.ok(
        "set_appearance",
        json!({ "appearance": { "textScale": 130 } }),
    );
    h.break_saving();
    let settings = h.ok("step_text_size", json!({ "step": "bigger" }));
    assert_eq!(settings["appearance"]["textScale"], 130);
}

#[test]
fn step_text_size_refuses_an_unknown_step() {
    let h = Harness::new();
    assert_invalid_arg(
        &h.err("step_text_size", json!({ "step": "huge" })),
        "step_text_size",
        "step",
    );
    h.break_saving();
    assert!(
        !h.err("step_text_size", json!({ "step": "bigger" }))
            .is_empty()
    );
    assert_eq!(h.settings()["appearance"]["textScale"], 110);
}

#[test]
fn set_recording_saves_the_recording_settings() {
    let h = Harness::new();
    let settings = h.ok(
        "set_recording",
        json!({ "recording": {
            "format": "gif",
            "fps": 60,
            "countdown": 3,
            "microphone": "",
            "camera": "cam-1",
            "webcamShape": "rounded",
            "source": "screen",
        } }),
    );
    let recording = &settings["recording"];
    assert_eq!(recording["format"], "gif");
    assert_eq!(recording["fps"], 60);
    assert_eq!(recording["countdown"], 3);
    assert_eq!(recording["microphone"], Value::Null);
    assert_eq!(recording["camera"], "cam-1");
    assert_eq!(recording["webcamShape"], "squircle");
    assert_eq!(recording["source"], "screen");
    assert_eq!(h.saved()["recording"], *recording);
}

#[test]
fn turning_ai_on_or_off_tells_the_other_windows() {
    use tauri::Listener;

    let h = Harness::new();
    let told = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let count = told.clone();
    h.app
        .listen_any(crate::commands::SETTINGS_CHANGED_EVENT, move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    let save = |enabled: bool, model: &str| {
        let ai = json!({ "enabled": enabled, "automaticDescriptions": false, "provider": "claudeCode", "claudeModel": model });
        h.ok(
            "set_preferences",
            json!({ "preferences": { "afterCapture": "nothing", "copyToClipboard": false, "ai": ai } }),
        );
    };
    save(true, "haiku");
    save(true, "sonnet");
    save(false, "sonnet");
    wait_for("the other windows to be told", || {
        told.load(std::sync::atomic::Ordering::SeqCst) == 2
    });
}

#[test]
fn a_saved_recording_setting_tells_the_other_windows() {
    use tauri::Listener;

    let h = Harness::new();
    let told = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let count = told.clone();
    h.app
        .listen_any(crate::commands::SETTINGS_CHANGED_EVENT, move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    h.ok("set_recording", json!({ "recording": { "fps": 60 } }));
    wait_for("the other windows to be told", || {
        told.load(std::sync::atomic::Ordering::SeqCst) == 1
    });
    h.err("set_recording", json!({ "recording": { "fps": 24 } }));
    assert_eq!(told.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn set_recording_refuses_unsupported_settings() {
    let h = Harness::new();
    assert_eq!(
        h.err("set_recording", json!({ "recording": { "fps": 24 } })),
        "recordings can be 30 or 60 fps, not 24"
    );
    assert_eq!(
        h.err("set_recording", json!({ "recording": { "countdown": 7 } })),
        "a recording can count down 0, 3, 5 or 10 seconds, not 7"
    );
    assert_invalid_arg(
        &h.err("set_recording", json!({ "recording": { "format": "avi" } })),
        "set_recording",
        "recording",
    );
    assert_eq!(h.settings()["recording"]["fps"], 30);
    assert!(!h.settings_file().exists());
}

#[test]
fn set_retention_saves_how_long_items_are_kept() {
    let h = Harness::new();
    let settings = h.ok(
        "set_retention",
        json!({ "retention": { "image": 30, "video": 7, "removal": "permanent" } }),
    );
    assert_eq!(
        settings["retention"],
        json!({ "image": 30, "gif": null, "video": 7, "removal": "permanent" })
    );
    assert_eq!(h.saved()["retention"], settings["retention"]);
}

#[test]
fn set_retention_keeps_items_at_least_a_day() {
    let h = Harness::new();
    assert_eq!(
        h.err("set_retention", json!({ "retention": { "gif": 0 } })),
        "items are kept for at least a day"
    );
    assert_invalid_arg(
        &h.err(
            "set_retention",
            json!({ "retention": { "removal": "shred" } }),
        ),
        "set_retention",
        "retention",
    );
    assert_eq!(h.settings()["retention"]["gif"], Value::Null);
    assert!(!h.settings_file().exists());
}

#[test]
fn set_show_in_dock_saves_the_choice() {
    let h = Harness::new();
    let settings = h.ok("set_show_in_dock", json!({ "enabled": false }));
    assert_eq!(settings["showInDock"], false);
    assert_eq!(h.saved()["showInDock"], false);
    assert_invalid_arg(
        &h.err("set_show_in_dock", json!({ "enabled": "yes" })),
        "set_show_in_dock",
        "enabled",
    );
    h.break_saving();
    assert!(
        !h.err("set_show_in_dock", json!({ "enabled": true }))
            .is_empty()
    );
    assert_eq!(h.settings()["showInDock"], false);
}

#[test]
fn set_last_export_folder_keeps_the_chosen_absolute_path() {
    let h = Harness::new();
    let folder = json!(h.dir.path().join("exports"));
    let settings = h.ok("set_last_export_folder", json!({ "folder": folder }));
    assert_eq!(settings["lastExportFolder"], folder);
    assert_eq!(h.saved()["lastExportFolder"], folder);
    assert!(
        !h.err("set_last_export_folder", json!({ "folder": "relative" }))
            .is_empty()
    );
    assert_eq!(h.settings()["lastExportFolder"], folder);
}

#[test]
fn turning_agent_access_off_stops_an_agents_recording_and_no_other() {
    use crate::record;
    for by_agent in [true, false] {
        let h = Harness::new();
        h.ok("set_agent_access", json!({ "enabled": true }));
        if by_agent {
            record::mark_test_agent_recording(h.app.handle());
        } else {
            record::mark_test_recording(h.app.handle(), None);
        }
        h.ok("set_agent_access", json!({ "enabled": true }));
        assert_eq!(h.ok("record_bar_status", json!({}))["phase"], "recording");
        h.ok("set_agent_access", json!({ "enabled": false }));
        assert_eq!(
            h.ok("record_bar_status", json!({}))["phase"],
            if by_agent { "saving" } else { "recording" }
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn an_agent_cannot_stop_the_users_recording() {
    let h = Harness::new();
    if crate::portal::is_wayland() {
        return;
    }
    crate::record::mark_test_recording(h.app.handle(), None);
    let refused = crate::agent::run(h.app.handle(), crate::control::Request::Stop).unwrap_err();
    assert!(refused.contains("the user's own"), "{refused}");
    assert_eq!(h.ok("record_bar_status", json!({}))["phase"], "recording");
}

#[test]
fn set_agent_access_saves_the_switch() {
    let h = Harness::new();
    let settings = h.ok("set_agent_access", json!({ "enabled": true }));
    assert_eq!(settings["agentAccess"], true);
    assert_eq!(h.saved()["agentAccess"], true);
    assert_invalid_arg(
        &h.err("set_agent_access", json!({})),
        "set_agent_access",
        "enabled",
    );
    h.break_saving();
    assert!(
        !h.err("set_agent_access", json!({ "enabled": false }))
            .is_empty()
    );
    assert_eq!(h.settings()["agentAccess"], true);
}

#[test]
fn editor_preferences_round_trip() {
    let h = Harness::new();
    assert_eq!(h.ok("get_editor_preferences", json!({})), json!({}));
    let preferences = json!({
        "color": "#ff0000",
        "highlighterColor": "#f5a524",
        "tool": "arrow",
        "widths": { "arrow": 4, "text": 24 },
        "fill": true,
        "blurMode": "blur",
        "backdrop": { "kind": "gradient" },
    });
    let saved = h.ok(
        "set_editor_preferences",
        json!({ "before": {}, "preferences": preferences }),
    );
    assert_eq!(saved, preferences);
    assert_eq!(h.ok("get_editor_preferences", json!({})), preferences);
    assert_eq!(h.saved()["editor"], preferences);
}

#[test]
fn set_editor_preferences_keeps_what_settings_owns() {
    let h = Harness::new();
    h.ok("set_auto_backdrop", json!({ "enabled": true }));
    h.ok("set_favorite_colors", json!({ "colors": ["#123456"] }));
    let saved = h.ok(
        "set_editor_preferences",
        json!({ "before": {}, "preferences": {
            "tool": "rect",
            "autoBackdrop": false,
            "favoriteColors": [],
        } }),
    );
    assert_eq!(
        saved,
        json!({ "tool": "rect", "autoBackdrop": true, "favoriteColors": ["#123456"] })
    );
}

#[test]
fn an_editor_saves_only_the_choices_it_changed() {
    let h = Harness::new();
    let before = json!({ "tool": "blur", "blurMode": "blur", "widths": { "arrow": 4, "text": 24, "step": 9 }, "textBackground": false, "fill": false });
    h.ok(
        "set_editor_preferences",
        json!({ "before": {}, "preferences": before }),
    );
    let mut first = before.clone();
    first["blurMode"] = json!("solid");
    first["widths"]["text"] = json!(30);
    first["textBackground"] = json!(true);
    let mut second = before.clone();
    second["tool"] = json!("text");
    second["widths"]["arrow"] = json!(12);
    second["widths"].as_object_mut().unwrap().remove("step");
    for change in [first, second.clone()] {
        h.ok(
            "set_editor_preferences",
            json!({ "before": before, "preferences": change }),
        );
    }
    assert_eq!(
        h.ok("get_editor_preferences", json!({})),
        json!({ "tool": "text", "blurMode": "solid", "widths": { "arrow": 12, "text": 30 }, "textBackground": true, "fill": false })
    );

    second["textStyle"] = json!("outline");
    let saved = h.ok(
        "set_editor_preferences",
        json!({ "before": before, "preferences": second }),
    );
    assert_eq!(saved["textStyle"], "outline");
    assert_eq!(saved["textBackground"], false);
}

#[test]
fn set_editor_preferences_refuses_invalid_preferences() {
    let h = Harness::new();
    assert_invalid_arg(
        &h.err(
            "set_editor_preferences",
            json!({ "before": {}, "preferences": { "widths": { "arrow": -1 } } }),
        ),
        "set_editor_preferences",
        "preferences",
    );
    h.break_saving();
    assert!(
        !h.err(
            "set_editor_preferences",
            json!({ "before": {}, "preferences": { "tool": "arrow" } }),
        )
        .is_empty()
    );
    assert_eq!(h.ok("get_editor_preferences", json!({})), json!({}));
}

#[test]
fn set_backdrop_presets_keeps_presets_with_a_backdrop() {
    let h = Harness::new();
    let kept = h.ok(
        "set_backdrop_presets",
        json!({ "presets": [
            { "id": "a", "name": "Sunset", "backdrop": { "kind": "gradient" } },
            { "id": "b", "name": "Broken", "backdrop": "not an object" },
        ] }),
    );
    assert_eq!(
        kept,
        json!([{ "id": "a", "name": "Sunset", "backdrop": { "kind": "gradient" } }])
    );
    assert_eq!(h.settings()["editor"]["backdropPresets"], kept);
    assert_eq!(h.saved()["editor"]["backdropPresets"], kept);
}

#[test]
fn set_backdrop_presets_refuses_a_preset_without_a_name() {
    let h = Harness::new();
    assert_invalid_arg(
        &h.err(
            "set_backdrop_presets",
            json!({ "presets": [{ "id": "a", "backdrop": {} }] }),
        ),
        "set_backdrop_presets",
        "presets",
    );
    h.break_saving();
    assert!(
        !h.err("set_backdrop_presets", json!({ "presets": [] }))
            .is_empty()
    );
}

#[test]
fn set_favorite_colors_keeps_distinct_hex_colours() {
    let h = Harness::new();
    let kept = h.ok(
        "set_favorite_colors",
        json!({ "colors": ["#FF0000", "red", "#ff0000", "#00ff00", "#12345"] }),
    );
    assert_eq!(kept, json!(["#ff0000", "#00ff00"]));
    assert_eq!(h.settings()["editor"]["favoriteColors"], kept);
    assert_eq!(h.saved()["editor"]["favoriteColors"], kept);
}

#[test]
fn set_favorite_colors_refuses_a_colour_that_is_not_a_list() {
    let h = Harness::new();
    assert_invalid_arg(
        &h.err("set_favorite_colors", json!({ "colors": "red" })),
        "set_favorite_colors",
        "colors",
    );
    h.break_saving();
    assert!(
        !h.err("set_favorite_colors", json!({ "colors": ["#000000"] }))
            .is_empty()
    );
}

#[test]
fn set_auto_backdrop_saves_the_switch() {
    let h = Harness::new();
    let settings = h.ok("set_auto_backdrop", json!({ "enabled": true }));
    assert_eq!(settings["editor"]["autoBackdrop"], true);
    assert_eq!(h.saved()["editor"]["autoBackdrop"], true);
    assert_invalid_arg(
        &h.err("set_auto_backdrop", json!({ "enabled": 1 })),
        "set_auto_backdrop",
        "enabled",
    );
    h.break_saving();
    assert!(
        !h.err("set_auto_backdrop", json!({ "enabled": false }))
            .is_empty()
    );
    assert_eq!(h.settings()["editor"]["autoBackdrop"], true);
}

#[test]
fn set_show_pointer_saves_the_switch() {
    let h = Harness::new();
    let settings = h.ok("set_show_pointer", json!({ "enabled": true }));
    assert_eq!(settings["editor"]["showPointer"], true);
    assert_eq!(h.saved()["editor"]["showPointer"], true);
    assert_invalid_arg(
        &h.err("set_show_pointer", json!({})),
        "set_show_pointer",
        "enabled",
    );
    h.break_saving();
    assert!(
        !h.err("set_show_pointer", json!({ "enabled": false }))
            .is_empty()
    );
    assert_eq!(h.settings()["editor"]["showPointer"], true);
}

#[test]
fn dismiss_ai_notice_clears_the_notice() {
    let h = Harness::with_stored(json!({ "ai": { "noticePending": true } }));
    assert_eq!(h.settings()["ai"]["noticePending"], true);
    let settings = h.ok("dismiss_ai_notice", json!({}));
    assert_eq!(settings["ai"]["noticePending"], false);
    assert_eq!(settings["ai"]["enabled"], false);
    assert_eq!(h.saved()["ai"]["noticePending"], false);
}

#[test]
fn dismiss_ai_notice_without_a_notice_writes_nothing() {
    let h = Harness::new();
    let settings = h.ok("dismiss_ai_notice", json!({}));
    assert_eq!(settings["ai"]["noticePending"], false);
    assert!(!h.settings_file().exists());
}

#[test]
fn dismiss_ai_notice_reports_a_failed_save() {
    let h = Harness::with_stored(json!({ "ai": { "noticePending": true } }));
    h.break_saving();
    assert!(!h.err("dismiss_ai_notice", json!({})).is_empty());
    assert_eq!(h.settings()["ai"]["noticePending"], true);
}

const INVOICE_CAPTURED_AT: &str = "2020-01-02T03:04:05+00:00";
const INVOICE_CAPTURED_MS: i64 = 1_577_934_245_000;

struct Seeded {
    folder: PathBuf,
    invoice: i64,
    plain: i64,
    clip: i64,
}

impl Seeded {
    fn originals(&self) -> PathBuf {
        self.folder.join(ORIGINALS_DIR)
    }

    fn invoice_path(&self) -> PathBuf {
        self.originals().join("invoice.png")
    }

    fn plain_path(&self) -> PathBuf {
        self.originals().join("plain.png")
    }
}

fn invoice_lines() -> Value {
    json!([{
        "text": "Total 42",
        "x": 1, "y": 2, "width": 6, "height": 2,
        "words": [
            { "text": "Total", "x": 1, "y": 2, "width": 3, "height": 2 },
            { "text": "42", "x": 5, "y": 2, "width": 2, "height": 2 },
        ],
    }])
}

impl Harness {
    fn seed(&self) -> Seeded {
        let folder = self.default_save_folder();
        let originals = folder.join(ORIGINALS_DIR);
        fs::create_dir_all(&originals).unwrap();
        write_png(&originals.join("invoice.png"), 8, 6);
        fs::write(
            capture::meta_path(&originals.join("invoice.png")),
            json!({
                "version": 1,
                "capturedAt": INVOICE_CAPTURED_AT,
                "mode": "region",
                "app": "Firefox",
                "windowTitle": "Quarterly report",
                "width": 8,
                "height": 6,
                "scaleFactor": 2.0,
            })
            .to_string(),
        )
        .unwrap();
        write_png(&originals.join("plain.png"), 8, 6);
        let recordings = folder.join(RECORDINGS_DIR);
        fs::create_dir_all(&recordings).unwrap();
        RgbaImage::new(4, 4)
            .save(recordings.join("clip.gif"))
            .unwrap();

        let library = self.app.state::<LibraryState>();
        let report = library.rescan(&folder, None).expect("the rescan");
        assert_eq!(report.added, 3);
        let folder = fs::canonicalize(&folder).unwrap();
        let id = |path: PathBuf| {
            library
                .lock()
                .id_for_path(&path)
                .unwrap()
                .unwrap_or_else(|| panic!("{} is in the Library", path.display()))
        };
        let seeded = Seeded {
            invoice: id(folder.join(ORIGINALS_DIR).join("invoice.png")),
            plain: id(folder.join(ORIGINALS_DIR).join("plain.png")),
            clip: id(folder.join(RECORDINGS_DIR).join("clip.gif")),
            folder,
        };
        let lines: Vec<OcrLine> = serde_json::from_value(invoice_lines()).unwrap();
        let mut library = library.lock();
        library.set_ocr_lines(seeded.invoice, &lines).unwrap();
        library
            .set_ai_description(
                seeded.invoice,
                &AiDescription {
                    description: "An invoice in a browser.".into(),
                    category: "receipt".into(),
                    tags: vec!["receipt".into(), "paper".into()],
                },
                "test-model",
            )
            .unwrap();
        seeded
    }

    fn listed(&self, id: i64) -> Value {
        let page = self.ok("library_list", json!({ "offset": 0, "limit": MAX_PAGE }));
        page["shots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|shot| shot["id"] == id)
            .unwrap_or_else(|| panic!("shot {id} is not listed"))
            .clone()
    }

    fn edit(&self, capture: &Path) {
        self.app
            .state::<EditorState>()
            .insert(LABEL, capture.to_owned());
    }
}

fn write_png(path: &Path, width: u32, height: u32) {
    RgbaImage::new(width, height).save(path).unwrap();
}

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    RgbaImage::new(width, height)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

fn dimensions(bytes: &[u8]) -> (u32, u32) {
    let image = image::load_from_memory(bytes).expect("an image");
    (image.width(), image.height())
}

fn path_json(path: &Path) -> Value {
    json!(path.to_string_lossy())
}

fn assert_starts_with(message: &str, prefix: &str) {
    assert!(
        message.starts_with(prefix),
        "expected a message starting with {prefix:?}, got: {message}"
    );
}

const NO_SHOT: &str = "no capture with id 999 in the library";
const NOT_A_RECORDING: &str = "That works on screenshots, not recordings.";

#[test]
fn library_unopened_is_null_for_a_library_that_opened() {
    assert_eq!(
        Harness::new().ok("library_unopened", json!({})),
        Value::Null
    );
}

#[test]
fn library_list_returns_the_shot_shape() {
    let h = Harness::new();
    let seeded = h.seed();
    let page = h.ok("library_list", json!({ "offset": 0, "limit": 50 }));
    assert_eq!(keys(&page), ["offset", "shots", "total"]);
    assert_eq!(page["offset"], 0);
    assert_eq!(page["total"], 3);
    let shots = page["shots"].as_array().unwrap();
    assert_eq!(shots.len(), 3);
    let invoice = &shots[2];
    assert_eq!(invoice["id"], seeded.invoice);
    assert_eq!(
        keys(invoice),
        [
            "aiCategory",
            "aiDescription",
            "aiTags",
            "aiWaiting",
            "app",
            "bytes",
            "capturedAt",
            "durationMs",
            "editedAt",
            "fileName",
            "height",
            "id",
            "keep",
            "kind",
            "mode",
            "notes",
            "path",
            "tags",
            "thumbPath",
            "thumbStale",
            "width",
            "windowTitle",
        ]
    );
    let path = seeded.invoice_path();
    assert_eq!(invoice["kind"], "image");
    assert_eq!(invoice["path"], path_json(&path));
    assert_eq!(invoice["fileName"], "invoice.png");
    let thumb = seeded.folder.join(THUMBS_DIR).join("invoice.png");
    assert_eq!(invoice["thumbPath"], path_json(&thumb));
    assert!(thumb.is_file());
    assert_eq!(invoice["capturedAt"], INVOICE_CAPTURED_MS);
    assert_eq!(invoice["mode"], "region");
    assert_eq!(invoice["app"], "Firefox");
    assert_eq!(invoice["windowTitle"], "Quarterly report");
    assert_eq!(
        (&invoice["width"], &invoice["height"]),
        (&json!(8), &json!(6))
    );
    assert_eq!(invoice["bytes"], fs::metadata(&path).unwrap().len());
    assert_eq!(invoice["durationMs"], Value::Null);
    assert_eq!(invoice["tags"], json!([]));
    assert_eq!(invoice["notes"], "");
    assert_eq!(invoice["aiDescription"], "An invoice in a browser.");
    assert_eq!(invoice["aiCategory"], "receipt");
    assert_eq!(invoice["aiTags"], json!(["paper", "receipt"]));
    assert_eq!(invoice["keep"], false);
    assert_eq!(invoice["editedAt"], Value::Null);
    assert_eq!(invoice["thumbStale"], false);

    let plain = h.listed(seeded.plain);
    assert_eq!(plain["mode"], Value::Null);
    assert_eq!(plain["app"], Value::Null);
    assert_eq!(plain["aiTags"], json!([]));
    let clip = h.listed(seeded.clip);
    assert_eq!(clip["kind"], "gif");
    assert_eq!(clip["fileName"], "clip.gif");
    assert_eq!((&clip["width"], &clip["height"]), (&json!(4), &json!(4)));
}

#[test]
fn library_list_pages_through_the_shots() {
    let h = Harness::new();
    let seeded = h.seed();
    let page = h.ok("library_list", json!({ "offset": 2, "limit": 1 }));
    assert_eq!(page["offset"], 2);
    assert_eq!(page["total"], 3);
    assert_eq!(page["shots"].as_array().unwrap().len(), 1);
    assert_eq!(page["shots"][0]["id"], seeded.invoice);
    let page = h.ok("library_list", json!({ "offset": 0, "limit": 0 }));
    assert_eq!(page["shots"].as_array().unwrap().len(), 1);
    let past = h.ok("library_list", json!({ "offset": 10, "limit": 5 }));
    assert_eq!(past["shots"], json!([]));
    assert_eq!(past["total"], 3);
    assert_invalid_arg(
        &h.err("library_list", json!({ "offset": 0 })),
        "library_list",
        "limit",
    );
    assert_invalid_arg(
        &h.err("library_list", json!({ "offset": -1, "limit": 5 })),
        "library_list",
        "offset",
    );
}

#[test]
fn library_set_tags_replaces_the_tags() {
    let h = Harness::new();
    let seeded = h.seed();
    let shot = h.ok(
        "library_set_tags",
        json!({ "id": seeded.plain, "tags": [" Work ", "work", "", "Q1   report"] }),
    );
    assert_eq!(shot["id"], seeded.plain);
    assert_eq!(shot["tags"], json!(["Q1 report", "Work"]));
    assert_eq!(h.listed(seeded.plain)["tags"], shot["tags"]);
    let cleared = h.ok(
        "library_set_tags",
        json!({ "id": seeded.plain, "tags": [] }),
    );
    assert_eq!(cleared["tags"], json!([]));
    assert_eq!(
        h.err("library_set_tags", json!({ "id": 999, "tags": ["x"] })),
        NO_SHOT
    );
    assert_invalid_arg(
        &h.err(
            "library_set_tags",
            json!({ "id": seeded.plain, "tags": "x" }),
        ),
        "library_set_tags",
        "tags",
    );
}

#[test]
fn library_remove_ai_tag_takes_one_ai_tag_off() {
    let h = Harness::new();
    let seeded = h.seed();
    let shot = h.ok(
        "library_remove_ai_tag",
        json!({ "id": seeded.invoice, "tag": "RECEIPT" }),
    );
    assert_eq!(shot["aiTags"], json!(["paper"]));
    assert_eq!(shot["aiDescription"], "An invoice in a browser.");
    assert_eq!(h.listed(seeded.invoice)["aiTags"], json!(["paper"]));
    let same = h.ok(
        "library_remove_ai_tag",
        json!({ "id": seeded.invoice, "tag": "missing" }),
    );
    assert_eq!(same["aiTags"], json!(["paper"]));
    assert_eq!(
        h.err(
            "library_remove_ai_tag",
            json!({ "id": 999, "tag": "paper" })
        ),
        NO_SHOT
    );
    assert_invalid_arg(
        &h.err("library_remove_ai_tag", json!({ "id": seeded.invoice })),
        "library_remove_ai_tag",
        "tag",
    );
}

#[test]
fn library_set_keep_stars_and_unstars() {
    let h = Harness::new();
    let seeded = h.seed();
    let shot = h.ok(
        "library_set_keep",
        json!({ "id": seeded.clip, "keep": true }),
    );
    assert_eq!(shot["keep"], true);
    assert_eq!(h.listed(seeded.clip)["keep"], true);
    let shot = h.ok(
        "library_set_keep",
        json!({ "id": seeded.clip, "keep": false }),
    );
    assert_eq!(shot["keep"], false);
    assert_eq!(
        h.err("library_set_keep", json!({ "id": 999, "keep": true })),
        NO_SHOT
    );
    assert_invalid_arg(
        &h.err(
            "library_set_keep",
            json!({ "id": seeded.clip, "keep": "yes" }),
        ),
        "library_set_keep",
        "keep",
    );
}

#[test]
fn library_set_notes_saves_the_notes() {
    let h = Harness::new();
    let seeded = h.seed();
    let shot = h.ok(
        "library_set_notes",
        json!({ "id": seeded.invoice, "notes": "Paid in March" }),
    );
    assert_eq!(shot["notes"], "Paid in March");
    assert_eq!(h.listed(seeded.invoice)["notes"], "Paid in March");
    assert_eq!(
        h.err("library_set_notes", json!({ "id": 999, "notes": "x" })),
        NO_SHOT
    );
    assert_invalid_arg(
        &h.err("library_set_notes", json!({ "id": "first", "notes": "x" })),
        "library_set_notes",
        "id",
    );
}

#[test]
fn library_rename_moves_the_file_and_its_sidecars() {
    let h = Harness::new();
    let seeded = h.seed();
    let old = seeded.invoice_path();
    let shot = h.ok(
        "library_rename",
        json!({ "id": seeded.invoice, "name": "  March invoice.PNG " }),
    );
    let new = seeded.originals().join("March invoice.png");
    assert_eq!(shot["id"], seeded.invoice);
    assert_eq!(shot["fileName"], "March invoice.png");
    assert_eq!(shot["path"], path_json(&new));
    let thumb = seeded.folder.join(THUMBS_DIR).join("March invoice.png");
    assert_eq!(shot["thumbPath"], path_json(&thumb));
    assert!(new.is_file() && !old.exists());
    assert!(capture::meta_path(&new).is_file());
    assert!(!capture::meta_path(&old).exists());
    assert!(thumb.is_file());
    assert_eq!(shot["app"], "Firefox");
    assert_eq!(h.listed(seeded.invoice)["path"], shot["path"]);

    let same = h.ok(
        "library_rename",
        json!({ "id": seeded.invoice, "name": "March invoice" }),
    );
    assert_eq!(same["path"], shot["path"]);
}

fn answer_when_asked_to_save<T: Send + 'static>(
    window: &WebviewWindow,
    saves: bool,
    seen: impl Fn() -> T + Send + 'static,
) -> std::sync::mpsc::Receiver<T> {
    use tauri::Listener;
    let (send, when_asked) = std::sync::mpsc::channel();
    let page = window.clone();
    window.listen(crate::closing::SAVE_EDITS_EVENT, move |event| {
        send.send(seen()).unwrap();
        let request = event.payload().parse().unwrap();
        let page = page.clone();
        std::thread::spawn(move || {
            let state = page.state::<crate::closing::ClosingState>();
            crate::closing::edits_saved(request, saves, page.clone(), state);
        });
    });
    when_asked
}

fn open_editor_page(h: &Harness, path: &Path, saves: bool) -> std::sync::mpsc::Receiver<bool> {
    let label = "editor-7";
    let window = WebviewWindowBuilder::new(&h.app, label, WebviewUrl::default())
        .build()
        .unwrap();
    h.app
        .state::<EditorState>()
        .insert(label, path.to_path_buf());
    let path = path.to_path_buf();
    answer_when_asked_to_save(&window, saves, move || path.is_file())
}

#[test]
fn an_open_editor_saves_what_is_being_typed_before_its_capture_is_renamed() {
    let h = Harness::new();
    let seeded = h.seed();
    let files_when_asked = open_editor_page(&h, &seeded.invoice_path(), true);
    let rename = json!({ "id": seeded.invoice, "name": "New" });
    assert_eq!(h.ok("library_rename", rename)["fileName"], "New.png");
    assert_eq!(files_when_asked.try_iter().collect::<Vec<_>>(), [true]);
}

#[test]
fn the_open_guide_saves_what_is_being_typed_before_another_takes_its_window() {
    let _alone = crate::steps::alone_with_no_open_guide();
    let h = Harness::new();
    let app = h.app.handle();
    let guide = |name: &str| {
        let path = h.dir.path().join(format!("{name}.guide.json"));
        fs::write(&path, json!({ "version": 1, "steps": [] }).to_string()).unwrap();
        path
    };
    crate::steps::show_guide(app, &guide("First")).unwrap();
    let window = app.get_webview_window(crate::windows::GUIDE_LABEL).unwrap();
    let title = |app: &crate::rt::AppHandle| crate::steps::guide_info(app.clone()).unwrap().title;
    let page = app.clone();
    let titles = answer_when_asked_to_save(&window, true, move || title(&page));
    crate::steps::show_guide(app, &guide("Second")).unwrap();
    assert_eq!(titles.try_iter().collect::<Vec<_>>(), ["First"]);
    assert_eq!(title(app), "Second");
}

#[test]
fn a_guide_that_cannot_be_saved_keeps_its_window() {
    let _alone = crate::steps::alone_with_no_open_guide();
    let h = Harness::new();
    let app = h.app.handle();
    let guide = h.dir.path().join("First.guide.json");
    fs::write(&guide, json!({ "version": 1, "steps": [] }).to_string()).unwrap();
    crate::steps::show_guide(app, &guide).unwrap();
    let window = app.get_webview_window(crate::windows::GUIDE_LABEL).unwrap();
    let _asked = answer_when_asked_to_save(&window, false, || ());
    crate::steps::show_guide(app, &h.dir.path().join("Second.guide.json")).unwrap();
    assert_eq!(h.ok("guide_info", json!({}))["title"], "First");
}

#[test]
fn a_capture_is_not_renamed_while_its_editor_cannot_save() {
    let h = Harness::new();
    let seeded = h.seed();
    let _files = open_editor_page(&h, &seeded.invoice_path(), false);
    assert_eq!(
        h.err(
            "library_rename",
            json!({ "id": seeded.invoice, "name": "New" })
        ),
        "The edits open in its editor could not be saved. Close that window first."
    );
    assert!(seeded.invoice_path().is_file());
}

#[test]
fn a_recording_is_not_renamed_while_one_it_is_joined_into_is_open() {
    let h = Harness::new();
    let joined = h.open_recording("joined.mp4");
    let used = joined.with_file_name("used.mp4");
    fs::write(&used, b"video bytes").unwrap();
    library::record_recording(h.app.handle(), &used, 1000);
    let id = h.ok("library_list", json!({ "offset": 0, "limit": 10 }))["shots"][0]["id"].clone();
    let clip = json!({ "id": "c", "source": "used.mp4", "startMs": 0, "endMs": 900 });
    let edits = json!({ "version": 2, "clips": [clip] });
    h.ok("recording_save_edits", json!({ "edits": edits }));
    let rename = json!({ "id": id, "name": "New" });
    assert_eq!(
        h.err("library_rename", rename.clone()),
        "It is part of joined.mp4, which is open in the video editor. Close that window first."
    );
    assert!(used.is_file());

    h.app
        .state::<crate::recording_editor::RecordingEditorState>()
        .remove(LABEL);
    assert_eq!(h.ok("library_rename", rename)["fileName"], "New.mp4");
    let saved = fs::read_to_string(joined.with_file_name("joined.edits.json")).unwrap();
    assert!(saved.contains("New.mp4") && !saved.contains("used.mp4"));
}

#[test]
fn a_recording_is_not_renamed_while_undo_could_bring_it_back() {
    let h = Harness::new();
    let joined = h.open_recording("joined.mp4");
    let used = joined.with_file_name("used.mp4");
    fs::write(&used, b"video bytes").unwrap();
    library::record_recording(h.app.handle(), &used, 1000);
    let id = h.ok("library_list", json!({ "offset": 0, "limit": 10 }))["shots"][0]["id"].clone();
    let clip = json!({ "id": "c", "source": "used.mp4", "startMs": 0, "endMs": 900 });
    crate::recording_editor::write_edits(&joined, &json!({ "version": 2, "clips": [clip] }))
        .unwrap();
    h.ok("recording_save_edits", json!({ "edits": { "version": 1 } }));
    let rename = json!({ "id": id, "name": "New" });
    assert_eq!(
        h.err("library_rename", rename.clone()),
        "Undo could bring it back into joined.mp4, which is open in the video editor. Close that window first."
    );
    assert!(used.is_file());

    h.app
        .state::<crate::recording_editor::RecordingEditorState>()
        .remove(LABEL);
    assert_eq!(h.ok("library_rename", rename)["fileName"], "New.mp4");
}

#[test]
fn a_recording_is_not_renamed_or_removed_while_it_is_exported() {
    use crate::recording_editor::RecordingEditorState;
    let h = Harness::new();
    let video = h.open_recording("tour.mp4");
    let _asked = answer_when_asked_to_save(&h.webview, true, || ());
    library::record_recording(h.app.handle(), &video, 1000);
    let id = h.ok("library_list", json!({ "offset": 0, "limit": 10 }))["shots"][0]["id"].clone();
    let editors = h.app.state::<RecordingEditorState>();
    let original = fs::canonicalize(&video).unwrap();
    editors.begin_export(LABEL, &original).unwrap();

    let busy = "It is being exported. Wait for the export to finish, or cancel it first.";
    let rename = json!({ "id": id, "name": "New" });
    assert_eq!(h.err("library_rename", rename.clone()), busy);
    assert_eq!(h.err("library_trash", json!({ "id": id })), busy);
    assert_eq!(h.err("library_delete", json!({ "id": id })), busy);
    assert_eq!(
        library::move_to_trash(h.app.handle(), &video),
        Err(busy.to_owned())
    );
    assert!(video.is_file());
    assert_eq!(editors.label_for(&video).as_deref(), Some(LABEL));

    editors.finish_export(LABEL);
    assert_eq!(h.ok("library_rename", rename)["fileName"], "New.mp4");
}

#[test]
fn a_transcript_follows_its_recording_and_goes_with_it() {
    use crate::transcribe::{TranscribeState, silent_transcript, transcript_path};
    let h = Harness::new();
    let video = h.open_recording("talk.mp4");
    let _asked = answer_when_asked_to_save(&h.webview, true, || ());
    library::record_recording(h.app.handle(), &video, 1000);
    let id = h.ok("library_list", json!({ "offset": 0, "limit": 10 }))["shots"][0]["id"].clone();
    let transcribing = h.app.state::<TranscribeState>();
    let opened = fs::canonicalize(&video).unwrap();

    transcribing.begin(LABEL, &opened).unwrap();
    h.ok("library_rename", json!({ "id": id, "name": "New" }));
    transcribing.save(LABEL, &silent_transcript()).unwrap();
    let renamed = video.with_file_name("New.mp4");
    assert!(transcript_path(&renamed).is_file());
    assert!(!transcript_path(&video).exists());

    transcribing.finish(LABEL);
    transcribing
        .begin(LABEL, &fs::canonicalize(&renamed).unwrap())
        .unwrap();
    h.ok("library_delete", json!({ "id": id }));
    assert_eq!(
        transcribing.save(LABEL, &silent_transcript()),
        Err("Transcribing cancelled".to_owned())
    );
    assert!(!transcript_path(&renamed).exists());
}

#[test]
fn library_rename_refuses_bad_and_taken_names() {
    let h = Harness::new();
    let seeded = h.seed();
    let rename = |name: &str| {
        h.err(
            "library_rename",
            json!({ "id": seeded.invoice, "name": name }),
        )
    };
    assert_eq!(rename("  "), "Give it a name.");
    assert_eq!(
        rename("a/b"),
        "A name can't contain / \\ : * ? \" < > | or control characters."
    );
    assert_eq!(rename(".hidden"), "A name can't start with a dot.");
    assert_eq!(rename("CON"), "Windows keeps that name for itself.");
    assert_eq!(rename(&"x".repeat(201)), "That name is too long.");
    assert_eq!(rename("plain"), "There is already a file called plain.png.");
    assert!(seeded.invoice_path().is_file());
    assert_eq!(h.listed(seeded.invoice)["fileName"], "invoice.png");
    assert_eq!(
        h.err("library_rename", json!({ "id": 999, "name": "x" })),
        NO_SHOT
    );
    assert_invalid_arg(
        &h.err("library_rename", json!({ "id": seeded.invoice })),
        "library_rename",
        "name",
    );

    fs::remove_file(seeded.plain_path()).unwrap();
    assert_eq!(
        h.err("library_rename", json!({ "id": seeded.plain, "name": "x" })),
        format!("{} no longer exists", seeded.plain_path().display())
    );
}

#[test]
fn library_duplicate_copies_the_file_tags_and_notes() {
    let h = Harness::new();
    let seeded = h.seed();
    h.ok(
        "library_set_tags",
        json!({ "id": seeded.invoice, "tags": ["work"] }),
    );
    h.ok(
        "library_set_notes",
        json!({ "id": seeded.invoice, "notes": "Paid" }),
    );
    let copy = h.ok("library_duplicate", json!({ "id": seeded.invoice }));
    let path = seeded.originals().join("invoice copy.png");
    assert_ne!(copy["id"], seeded.invoice);
    assert_eq!(copy["fileName"], "invoice copy.png");
    assert_eq!(copy["path"], path_json(&path));
    assert_eq!(copy["tags"], json!(["work"]));
    assert_eq!(copy["notes"], "Paid");
    assert_eq!(copy["capturedAt"], INVOICE_CAPTURED_MS);
    assert_eq!(copy["app"], "Firefox");
    assert!(path.is_file());
    assert!(capture::meta_path(&path).is_file());
    assert!(seeded.invoice_path().is_file());
    assert_eq!(h.library_total(), 4);

    let second = h.ok("library_duplicate", json!({ "id": seeded.invoice }));
    assert_eq!(second["fileName"], "invoice copy 2.png");
    assert_eq!(h.err("library_duplicate", json!({ "id": 999 })), NO_SHOT);
    assert_invalid_arg(
        &h.err("library_duplicate", json!({})),
        "library_duplicate",
        "id",
    );
    fs::remove_file(seeded.plain_path()).unwrap();
    assert_eq!(
        h.err("library_duplicate", json!({ "id": seeded.plain })),
        format!("{} no longer exists", seeded.plain_path().display())
    );
}

#[test]
fn library_delete_removes_the_file_its_sidecars_and_row() {
    let h = Harness::new();
    let seeded = h.seed();
    let path = seeded.invoice_path();
    let thumb = seeded.folder.join(THUMBS_DIR).join("invoice.png");
    assert!(thumb.is_file());
    assert_eq!(
        h.ok("library_delete", json!({ "id": seeded.invoice })),
        Value::Null
    );
    assert!(!path.exists());
    assert!(!capture::meta_path(&path).exists());
    assert!(!thumb.exists());
    assert_eq!(h.library_total(), 2);
    assert!(seeded.plain_path().is_file());
    assert_eq!(
        h.err("library_delete", json!({ "id": seeded.invoice })),
        format!("no capture with id {} in the library", seeded.invoice)
    );
    assert_invalid_arg(
        &h.err("library_delete", json!({ "id": null })),
        "library_delete",
        "id",
    );
}

#[test]
fn library_export_writes_the_chosen_format() {
    let h = Harness::new();
    let seeded = h.seed();
    let out = h.dir.path().join("exports");
    fs::create_dir_all(&out).unwrap();

    let jpg = out.join("invoice.jpg");
    let written = h.ok(
        "library_export",
        json!({ "id": seeded.invoice, "target": jpg.to_string_lossy() }),
    );
    assert_eq!(written, path_json(&jpg));
    let image = image::open(&jpg).expect("a JPEG");
    assert_eq!((image.width(), image.height()), (8, 6));

    let first = h.ok(
        "library_export",
        json!({ "id": seeded.invoice, "target": out.to_string_lossy() }),
    );
    assert_eq!(first, path_json(&out.join("invoice.png")));
    assert_eq!(
        fs::read(out.join("invoice.png")).unwrap(),
        fs::read(seeded.invoice_path()).unwrap()
    );
    let second = h.ok(
        "library_export",
        json!({ "id": seeded.invoice, "target": out.to_string_lossy() }),
    );
    assert_eq!(second, path_json(&out.join("invoice 2.png")));

    let gif = out.join("clip.gif");
    h.ok(
        "library_export",
        json!({ "id": seeded.clip, "target": gif.to_string_lossy() }),
    );
    assert_eq!(
        fs::read(&gif).unwrap(),
        fs::read(seeded.folder.join(RECORDINGS_DIR).join("clip.gif")).unwrap()
    );
}

#[test]
fn library_export_refuses_bad_targets() {
    let h = Harness::new();
    let seeded = h.seed();
    let out = h.dir.path().join("exports");
    fs::create_dir_all(&out).unwrap();
    let export = |id: i64, target: &Path| {
        h.err(
            "library_export",
            json!({ "id": id, "target": target.to_string_lossy() }),
        )
    };
    assert_eq!(
        export(seeded.invoice, &out.join("invoice.bmp")),
        "A screenshot exports as .png, .jpg or .webp: give the file one of those names."
    );
    assert_eq!(
        export(seeded.clip, &out.join("clip.mp4")),
        "A recording is exported as it is: give the file a .gif name."
    );
    let meta = capture::meta_path(&seeded.invoice_path());
    let before = fs::read(&meta).unwrap();
    assert_eq!(
        export(seeded.invoice, &meta),
        "export would overwrite the original capture; choose another file"
    );
    assert_eq!(fs::read(&meta).unwrap(), before);
    assert_eq!(export(999, &out.join("x.png")), NO_SHOT);
    assert_invalid_arg(
        &h.err("library_export", json!({ "id": seeded.invoice })),
        "library_export",
        "target",
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}

#[test]
fn library_image_sends_the_original_bytes() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.bytes("library_image", json!({ "id": seeded.invoice })),
        fs::read(seeded.invoice_path()).unwrap()
    );
    assert_eq!(
        h.err("library_image", json!({ "id": seeded.clip })),
        NOT_A_RECORDING
    );
    assert_eq!(h.err("library_image", json!({ "id": 999 })), NO_SHOT);
    fs::remove_file(seeded.plain_path()).unwrap();
    assert_eq!(
        h.err("library_image", json!({ "id": seeded.plain })),
        format!("{} no longer exists", seeded.plain_path().display())
    );
}

#[test]
fn library_thumbnail_sends_the_thumbnail_png() {
    let h = Harness::new();
    let seeded = h.seed();
    let thumb = h.bytes("library_thumbnail", json!({ "id": seeded.invoice }));
    assert_eq!(dimensions(&thumb), (8, 6));
    assert_eq!(
        thumb,
        fs::read(seeded.folder.join(THUMBS_DIR).join("invoice.png")).unwrap()
    );
    let plain_thumb = seeded.folder.join(THUMBS_DIR).join("plain.png");
    fs::remove_file(&plain_thumb).unwrap();
    let made = h.bytes("library_thumbnail", json!({ "id": seeded.plain }));
    assert_eq!(dimensions(&made), (8, 6));
    assert!(plain_thumb.is_file());
    assert_eq!(h.err("library_thumbnail", json!({ "id": 999 })), NO_SHOT);

    fs::write(
        capture::annotations_path(&seeded.plain_path()),
        json!({ "version": 1, "shapes": [] }).to_string(),
    )
    .unwrap();
    fs::remove_file(&plain_thumb).unwrap();
    assert_eq!(
        h.err("library_thumbnail", json!({ "id": seeded.plain })),
        "the edited capture has no thumbnail yet"
    );
    assert!(!plain_thumb.exists());
}

fn thumbnail_headers(id: Option<i64>, edited_at: Option<i64>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(id) = id {
        headers.insert(THUMBNAIL_ID_HEADER, HeaderValue::from(id));
    }
    if let Some(edited_at) = edited_at {
        headers.insert(THUMBNAIL_EDITED_HEADER, HeaderValue::from(edited_at));
    }
    headers
}

#[test]
fn library_save_thumbnail_saves_the_drawn_thumbnail() {
    let h = Harness::new();
    let seeded = h.seed();
    fs::File::options()
        .write(true)
        .open(seeded.folder.join(THUMBS_DIR).join("invoice.png"))
        .and_then(|thumb| {
            thumb.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        })
        .unwrap();
    fs::write(
        capture::annotations_path(&seeded.invoice_path()),
        json!({ "version": 1, "shapes": [{ "kind": "arrow" }] }).to_string(),
    )
    .unwrap();
    let edited_at = h.ok("library_annotations", json!({ "id": seeded.invoice }))["editedAt"]
        .as_i64()
        .expect("when the edits were saved");
    let before = h.listed(seeded.invoice);
    assert_eq!(before["editedAt"], edited_at);
    assert_eq!(before["thumbStale"], true);

    let saved = h.invoke_raw(
        "library_save_thumbnail",
        png_bytes(4, 3),
        thumbnail_headers(Some(seeded.invoice), Some(edited_at)),
    );
    assert_eq!(saved, Ok(Value::Null));
    let shot = h.listed(seeded.invoice);
    assert_eq!(shot["thumbStale"], false);
    assert_eq!(shot["editedAt"], edited_at);
    let thumb = h.bytes("library_thumbnail", json!({ "id": seeded.invoice }));
    assert_eq!(dimensions(&thumb), (4, 3));
}

#[test]
fn library_save_thumbnail_refuses_bad_requests() {
    let h = Harness::new();
    let seeded = h.seed();
    let sidecar = capture::annotations_path(&seeded.invoice_path());
    fs::write(&sidecar, json!({ "version": 1, "shapes": [] }).to_string()).unwrap();
    let edited_at = h.ok("library_annotations", json!({ "id": seeded.invoice }))["editedAt"]
        .as_i64()
        .unwrap();
    let thumb = seeded.folder.join(THUMBS_DIR).join("invoice.png");
    let before = fs::read(&thumb).unwrap();
    let save =
        |headers: HeaderMap| match h.invoke_raw("library_save_thumbnail", png_bytes(4, 3), headers)
        {
            Err(Value::String(message)) => message,
            other => panic!("library_save_thumbnail did not fail with a message: {other:?}"),
        };
    assert_eq!(
        save(thumbnail_headers(None, Some(edited_at))),
        "missing the capture's id"
    );
    assert_eq!(
        save(thumbnail_headers(Some(seeded.invoice), None)),
        "missing when the edits were saved"
    );
    assert_eq!(
        save(thumbnail_headers(Some(seeded.clip), Some(edited_at))),
        NOT_A_RECORDING
    );
    assert_eq!(save(thumbnail_headers(Some(999), Some(edited_at))), NO_SHOT);
    assert_eq!(
        save(thumbnail_headers(
            Some(seeded.invoice),
            Some(edited_at - 1_000)
        )),
        "the capture was edited again while it was drawn"
    );
    let json_body = h.call(
        "library_save_thumbnail",
        InvokeBody::Json(json!({})),
        thumbnail_headers(Some(seeded.invoice), Some(edited_at)),
    );
    assert_eq!(json_body.err(), Some(json!("expected image bytes")));
    assert_eq!(fs::read(&thumb).unwrap(), before);
}

#[test]
fn library_text_says_how_far_ocr_has_got() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.ok("library_text", json!({ "id": seeded.invoice })),
        json!({ "state": "read", "text": "Total 42" })
    );
    assert_eq!(
        h.ok("library_text", json!({ "id": seeded.plain })),
        json!({ "state": "waiting" })
    );
    h.app
        .state::<LibraryState>()
        .lock()
        .mark_ocr_failed(seeded.plain)
        .unwrap();
    assert_eq!(
        h.ok("library_text", json!({ "id": seeded.plain })),
        json!({ "state": "failed" })
    );
    assert_eq!(
        h.ok("library_text", json!({ "id": seeded.clip })),
        json!({ "state": "read", "text": "" })
    );
    assert_eq!(h.err("library_text", json!({ "id": 999 })), NO_SHOT);
}

#[test]
fn library_words_sends_the_word_boxes() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.ok("library_words", json!({ "id": seeded.invoice })),
        invoice_lines()
    );
    assert_eq!(
        h.ok("library_words", json!({ "id": seeded.plain })),
        Value::Null
    );
    assert_eq!(
        h.ok("library_words", json!({ "id": seeded.clip })),
        Value::Null
    );
    assert_eq!(h.err("library_words", json!({ "id": 999 })), NO_SHOT);
}

#[test]
fn library_shot_id_finds_a_capture_by_path() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.ok(
            "library_shot_id",
            json!({ "path": seeded.invoice_path().to_string_lossy() })
        ),
        seeded.invoice
    );
    let roundabout = seeded
        .originals()
        .join("..")
        .join(ORIGINALS_DIR)
        .join("plain.png");
    assert_eq!(
        h.ok(
            "library_shot_id",
            json!({ "path": roundabout.to_string_lossy() })
        ),
        seeded.plain
    );
    let unknown = seeded.originals().join("unknown.png");
    assert_eq!(
        h.ok(
            "library_shot_id",
            json!({ "path": unknown.to_string_lossy() })
        ),
        Value::Null
    );
    assert_invalid_arg(
        &h.err("library_shot_id", json!({})),
        "library_shot_id",
        "path",
    );
}

#[test]
fn library_open_with_supported_says_whether_a_chooser_exists() {
    let h = Harness::new();
    assert_eq!(
        h.ok("library_open_with_supported", json!({})),
        cfg!(any(target_os = "linux", target_os = "windows"))
    );
}

#[test]
fn library_search_finds_words_with_a_snippet() {
    let h = Harness::new();
    let seeded = h.seed();
    let page = h.ok(
        "library_search",
        json!({ "query": { "text": "quart" }, "offset": 0, "limit": 20 }),
    );
    assert_eq!(keys(&page), ["hits", "offset", "total"]);
    assert_eq!(page["total"], 1);
    assert_eq!(page["offset"], 0);
    let hit = &page["hits"][0];
    assert_eq!(keys(hit), ["field", "shot", "snippet"]);
    assert_eq!(hit["shot"]["id"], seeded.invoice);
    assert_eq!(hit["shot"]["aiTags"], json!(["paper", "receipt"]));
    assert_eq!(hit["field"], "windowTitle");
    let parts = hit["snippet"].as_array().unwrap();
    assert!(parts.iter().all(|part| keys(part) == ["hit", "text"]));
    assert!(
        parts
            .iter()
            .any(|part| part["hit"] == true && part["text"] == "Quarterly"),
        "the snippet marks the match: {parts:?}"
    );

    let by_text = h.ok(
        "library_search",
        json!({ "query": { "text": "total" }, "offset": 0, "limit": 20 }),
    );
    assert_eq!(by_text["hits"][0]["field"], "text");
    let none = h.ok(
        "library_search",
        json!({ "query": { "text": "zebra" }, "offset": 0, "limit": 20 }),
    );
    assert_eq!(none, json!({ "hits": [], "offset": 0, "total": 0 }));
}

#[test]
fn library_search_filters_without_words() {
    let h = Harness::new();
    let seeded = h.seed();
    let search = |query: Value| {
        h.ok(
            "library_search",
            json!({ "query": query, "offset": 0, "limit": 20 }),
        )
    };
    let ids = |page: &Value| -> Vec<Value> {
        page["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["shot"]["id"].clone())
            .collect()
    };
    let all = search(json!({}));
    assert_eq!(all["total"], 3);
    assert_eq!(all["hits"][0]["field"], Value::Null);
    assert_eq!(all["hits"][0]["snippet"], json!([]));
    assert_eq!(
        ids(&search(json!({ "kind": "recording" }))),
        [json!(seeded.clip)]
    );
    assert_eq!(search(json!({ "kind": "image" }))["total"], 2);
    assert_eq!(
        ids(&search(json!({ "app": "Firefox" }))),
        [json!(seeded.invoice)]
    );
    assert_eq!(
        ids(&search(json!({ "tag": "RECEIPT" }))),
        [json!(seeded.invoice)]
    );
    assert_eq!(
        ids(&search(json!({ "category": "receipt" }))),
        [json!(seeded.invoice)]
    );
    assert_eq!(
        ids(&search(json!({ "to": INVOICE_CAPTURED_MS + 1 }))),
        [json!(seeded.invoice)]
    );
    assert_eq!(
        search(json!({ "from": INVOICE_CAPTURED_MS + 1 }))["total"],
        2
    );
    assert_invalid_arg(
        &h.err(
            "library_search",
            json!({ "query": { "from": "yesterday" }, "offset": 0, "limit": 20 }),
        ),
        "library_search",
        "query",
    );
    assert_invalid_arg(
        &h.err("library_search", json!({ "query": {}, "offset": 0 })),
        "library_search",
        "limit",
    );
}

#[test]
fn library_sidebar_counts_apps_and_tags() {
    let h = Harness::new();
    assert_eq!(
        h.ok("library_sidebar", json!({})),
        json!({ "total": 0, "recordings": 0, "apps": [], "tags": [] })
    );
    let seeded = h.seed();
    h.ok(
        "library_set_tags",
        json!({ "id": seeded.plain, "tags": ["paper", "work"] }),
    );
    assert_eq!(
        h.ok("library_sidebar", json!({})),
        json!({
            "total": 3,
            "recordings": 1,
            "apps": [{ "name": "Firefox", "count": 1 }],
            "tags": [
                { "name": "paper", "count": 2 },
                { "name": "receipt", "count": 1 },
                { "name": "work", "count": 1 },
            ],
        })
    );
}

#[test]
fn library_filter_options_lists_apps_tags_and_categories() {
    let h = Harness::new();
    assert_eq!(
        h.ok("library_filter_options", json!({})),
        json!({ "apps": [], "tags": [], "categories": [] })
    );
    let seeded = h.seed();
    h.ok(
        "library_set_tags",
        json!({ "id": seeded.plain, "tags": ["Work", "Paper"] }),
    );
    let options = h.ok("library_filter_options", json!({}));
    assert_eq!(options["apps"], json!(["Firefox"]));
    assert_eq!(options["categories"], json!(["receipt"]));
    let tags: Vec<String> = options["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tag| tag.as_str().unwrap().to_lowercase())
        .collect();
    assert_eq!(tags, ["paper", "receipt", "work"]);
}

#[test]
fn library_storage_sizes_each_kind_and_what_is_due() {
    let h = Harness::new();
    let seeded = h.seed();
    let size = |path: &Path| fs::metadata(path).unwrap().len();
    let invoice = size(&seeded.invoice_path());
    let plain = size(&seeded.plain_path());
    let clip = size(&seeded.folder.join(RECORDINGS_DIR).join("clip.gif"));

    let storage = h.ok("library_storage", json!({}));
    assert_eq!(
        keys(&storage),
        ["disk", "due", "failed", "gif", "image", "unproven", "video"]
    );
    assert_eq!(
        storage["image"],
        json!({ "count": 2, "bytes": invoice + plain })
    );
    assert_eq!(storage["gif"], json!({ "count": 1, "bytes": clip }));
    assert_eq!(storage["video"], json!({ "count": 0, "bytes": 0 }));
    assert_eq!(keys(&storage["disk"]), ["free", "total"]);
    assert!(storage["disk"]["total"].as_u64().unwrap() > 0);
    let nothing = json!({ "count": 0, "bytes": 0 });
    assert_eq!(
        storage["due"],
        json!({ "image": nothing, "gif": nothing, "video": nothing })
    );

    let day = h.ok(
        "library_storage",
        json!({ "candidate": { "image": 1, "gif": 1 } }),
    );
    assert_eq!(day["due"]["image"], json!({ "count": 1, "bytes": invoice }));
    assert_eq!(day["due"]["gif"], nothing);
    h.ok(
        "library_set_keep",
        json!({ "id": seeded.invoice, "keep": true }),
    );
    let kept = h.ok("library_storage", json!({ "candidate": { "image": 1 } }));
    assert_eq!(kept["due"]["image"], nothing);
    let purge = h.ok("library_storage", json!({ "candidate": { "image": 0 } }));
    assert_eq!(purge["due"]["image"], nothing);
    assert_eq!(purge["unproven"], 1, "nothing says Grab-it made plain.png");
    h.ok(
        "library_set_tags",
        json!({ "id": seeded.plain, "tags": ["work"] }),
    );
    let tagged = h.ok("library_storage", json!({ "candidate": { "image": 0 } }));
    assert_eq!(tagged["unproven"], 0);

    assert_invalid_arg(
        &h.err(
            "library_storage",
            json!({ "candidate": { "removal": "shred" } }),
        ),
        "library_storage",
        "candidate",
    );
}

fn old_captures(h: &Harness, count: u32) -> Vec<PathBuf> {
    use chrono::{Duration as Days, Local};
    let folder = h.default_save_folder();
    (0..count)
        .map(|n| {
            capture::save_capture(
                &crate::media::SaveDestination::flat(&folder),
                &RgbaImage::new(4, 4),
                capture::CaptureMode::Region,
                &capture::Foreground::default(),
                None,
                Local::now() - Days::days(90) - Days::seconds(i64::from(n)),
            )
            .unwrap()
            .path
        })
        .collect()
}

#[test]
fn automatic_cleanup_follows_a_keep_setting_changed_while_it_runs() {
    use tauri::Listener;
    let h = Harness::with_stored(json!({
        "retention": { "image": 30, "removal": "permanent" },
    }));
    h.app.manage(crate::storage::CleanupLock::default());
    let captures = old_captures(&h, 4);
    h.app
        .state::<LibraryState>()
        .rescan(&h.default_save_folder(), None)
        .unwrap();

    let app = h.app.handle().clone();
    h.app
        .listen_any(crate::storage::CLEANUP_PROGRESS_EVENT, move |_| {
            crate::commands::set_retention(
                crate::settings::Retention {
                    removal: crate::settings::Removal::Permanent,
                    ..Default::default()
                },
                app.state(),
            )
            .unwrap();
        });
    crate::storage::clean_up_automatically(h.app.handle());

    let left = captures.iter().filter(|path| path.exists()).count();
    assert_eq!(left, 3, "nothing goes once everything is kept forever");
    assert_eq!(h.library_total(), 3);
}

#[test]
fn editor_info_describes_the_editors_capture() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.err("editor_info", json!({})),
        "this window is not an editor"
    );
    h.edit(&seeded.invoice_path());
    assert_eq!(
        h.ok("editor_info", json!({})),
        json!({
            "path": seeded.invoice_path().to_string_lossy(),
            "fileName": "invoice.png",
            "annotations": null,
            "scaleFactor": 2.0,
            "pointer": null,
            "hasNewer": true,
            "hasOlder": false,
        })
    );
    h.edit(&seeded.plain_path());
    let plain = h.ok("editor_info", json!({}));
    assert_eq!(plain["fileName"], "plain.png");
    assert_eq!(plain["scaleFactor"], Value::Null);
    assert_eq!(
        (&plain["hasNewer"], &plain["hasOlder"]),
        (&json!(false), &json!(true))
    );
    let outside = h.dir.path().join("outside.png");
    write_png(&outside, 2, 2);
    h.edit(&outside);
    let info = h.ok("editor_info", json!({}));
    assert_eq!(
        (&info["hasNewer"], &info["hasOlder"]),
        (&json!(false), &json!(false))
    );
}

#[test]
fn editor_step_moves_to_the_neighbouring_image_capture() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.err("editor_step", json!({ "direction": "older" })),
        "this window is not an editor"
    );
    h.edit(&seeded.plain_path());
    assert_eq!(
        h.ok("editor_step", json!({ "direction": "newer" })),
        "stayed"
    );
    assert_eq!(
        h.ok("editor_step", json!({ "direction": "older" })),
        "moved"
    );
    let info = h.ok("editor_info", json!({}));
    assert_eq!(info["fileName"], "invoice.png");
    assert_eq!(info["path"], path_json(&seeded.invoice_path()));
    assert_eq!(
        (&info["hasNewer"], &info["hasOlder"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(
        h.ok("editor_step", json!({ "direction": "older" })),
        "stayed"
    );

    let other = WebviewWindowBuilder::new(&h.app, "editor-other", WebviewUrl::default())
        .build()
        .expect("a second mock webview");
    let editors = h.app.state::<EditorState>();
    editors.insert(other.label(), seeded.plain_path());
    assert_eq!(
        h.ok("editor_step", json!({ "direction": "newer" })),
        "focused"
    );
    assert_eq!(h.ok("editor_info", json!({}))["fileName"], "invoice.png");

    assert!(
        h.err("editor_step", json!({ "direction": "sideways" }))
            .contains("sideways")
    );
}

#[test]
fn editor_save_annotations_round_trips_the_sidecar() {
    let h = Harness::new();
    let seeded = h.seed();
    let path = seeded.invoice_path();
    let original = fs::read(&path).unwrap();
    h.edit(&path);
    assert_eq!(
        h.ok("library_annotations", json!({ "id": seeded.invoice })),
        json!({
            "annotations": null,
            "scaleFactor": 2.0,
            "pointer": null,
            "showPointer": false,
            "editedAt": null,
        })
    );
    let annotations = json!({
        "version": 1,
        "shapes": [{ "kind": "arrow", "from": [1, 1], "to": [5, 4] }],
        "backdrop": { "kind": "gradient" },
    });
    assert_eq!(
        h.ok(
            "editor_save_annotations",
            json!({ "annotations": annotations })
        ),
        Value::Null
    );
    let sidecar = capture::annotations_path(&path);
    let saved: Value = serde_json::from_str(&fs::read_to_string(&sidecar).unwrap()).unwrap();
    assert_eq!(saved["shapes"], annotations["shapes"]);
    assert_eq!(saved["backdrop"], annotations["backdrop"]);
    assert_eq!(h.ok("editor_info", json!({}))["annotations"], annotations);

    let read = h.ok("library_annotations", json!({ "id": seeded.invoice }));
    assert_eq!(
        keys(&read),
        [
            "annotations",
            "editedAt",
            "pointer",
            "scaleFactor",
            "showPointer"
        ]
    );
    assert_eq!(read["annotations"], annotations);
    assert_eq!(read["scaleFactor"], 2.0);
    let edited_at = read["editedAt"].as_i64().expect("when it was saved");
    let shot = h.listed(seeded.invoice);
    assert_eq!(shot["editedAt"], edited_at);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn editor_save_annotations_refuses_an_unknown_sidecar() {
    let h = Harness::new();
    let seeded = h.seed();
    let path = seeded.invoice_path();
    assert_eq!(
        h.err(
            "editor_save_annotations",
            json!({ "annotations": { "version": 1, "shapes": [] } }),
        ),
        "this window is not an editor"
    );
    h.edit(&path);
    assert_eq!(
        h.err(
            "editor_save_annotations",
            json!({ "annotations": { "version": 2, "shapes": [] } }),
        ),
        "unsupported annotations version 2"
    );
    assert_eq!(
        h.err(
            "editor_save_annotations",
            json!({ "annotations": { "version": 1 } }),
        ),
        "annotations need a `shapes` list"
    );
    assert_invalid_arg(
        &h.err("editor_save_annotations", json!({})),
        "editor_save_annotations",
        "annotations",
    );
    assert!(!capture::annotations_path(&path).exists());
}

#[test]
fn library_annotations_refuses_what_it_cannot_read() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.err("library_annotations", json!({ "id": seeded.clip })),
        NOT_A_RECORDING
    );
    assert_eq!(h.err("library_annotations", json!({ "id": 999 })), NO_SHOT);
    let sidecar = capture::annotations_path(&seeded.invoice_path());
    fs::write(&sidecar, "{ not json").unwrap();
    let unparsable = format!("could not parse {}: ", sidecar.display());
    assert_starts_with(
        &h.err("library_annotations", json!({ "id": seeded.invoice })),
        &unparsable,
    );
    h.edit(&seeded.invoice_path());
    assert_starts_with(&h.err("editor_info", json!({})), &unparsable);
    fs::write(&sidecar, json!({ "version": 9, "shapes": [] }).to_string()).unwrap();
    assert_eq!(
        h.err("library_annotations", json!({ "id": seeded.invoice })),
        "unsupported annotations version 9"
    );
}

#[test]
fn the_card_follows_a_capture_renamed_in_the_library() {
    let h = Harness::new();
    let seeded = h.seed();
    let old = seeded.invoice_path();
    let state = h.app.state::<crate::quick::QuickState>();
    let generation = state.hold(crate::quick::QuickItem::capture(&old, (8, 6), false));
    let renamed = h.ok(
        "library_rename",
        json!({ "id": seeded.invoice, "name": "March" }),
    );
    let card = h.ok("quick_info", json!({}));
    assert_eq!(card["generation"], generation);
    assert_eq!(card["item"]["path"], renamed["path"]);
    assert_eq!(card["item"]["fileName"], "March.png");

    for action in ["delete", "copy"] {
        let generation = state.hold(crate::quick::QuickItem::Recorded {
            path: old.clone(),
            file_name: "invoice.png".into(),
            duration_ms: 1_000,
            bytes: 10,
            format: crate::settings::RecordingFormat::Gif,
            fallback: None,
        });
        let said = h.err(
            "quick_action",
            json!({ "action": action, "generation": generation }),
        );
        assert_eq!(said, "invoice.png is no longer there.", "{action}");
    }
}

#[test]
fn the_card_never_gives_the_original_of_an_edited_capture() {
    let h = Harness::new();
    let seeded = h.seed();
    let path = seeded.invoice_path();
    let item = crate::quick::QuickItem::capture(&path, (8, 6), false);
    let generation = h.app.state::<crate::quick::QuickState>().hold(item);
    let edits = || h.invoke("quick_edits", json!({ "generation": generation }));
    let act = |action: &str| {
        h.err(
            "quick_action",
            json!({ "action": action, "generation": generation }),
        )
    };
    assert_eq!(edits(), Ok(Value::Null));

    let annotations = json!({ "version": 1, "shapes": [{ "type": "blur" }] });
    let sidecar = capture::annotations_path(&path);
    fs::write(&sidecar, annotations.to_string()).unwrap();
    let saved = edits().unwrap();
    assert_eq!(saved["annotations"], annotations);
    assert_eq!(saved["scaleFactor"], 2.0);
    for action in ["copy", "pin"] {
        assert_eq!(
            act(action),
            "This capture has just been edited. Try again.",
            "{action}"
        );
    }
    assert_eq!(
        h.bytes("quick_image", json!({ "generation": generation })),
        fs::read(&path).unwrap()
    );
    let assets = capture::assets_dir(&path);
    fs::create_dir_all(&assets).unwrap();
    fs::copy(seeded.plain_path(), assets.join("logo.png")).unwrap();
    assert_eq!(
        h.bytes(
            "quick_asset_image",
            json!({ "generation": generation, "name": "logo.png" })
        ),
        fs::read(seeded.plain_path()).unwrap()
    );

    fs::write(&sidecar, json!({ "version": 9, "shapes": [] }).to_string()).unwrap();
    let unknown = "unsupported annotations version 9";
    assert_eq!(edits(), Err(json!(unknown)));
    for action in ["copy", "pin"] {
        assert_eq!(act(action), unknown, "{action}");
    }

    let newer = json!({ "generation": generation + 1 });
    assert_eq!(h.ok("quick_edits", newer.clone()), Value::Null);
    assert_eq!(
        h.err("quick_image", newer),
        "there is no capture on the card"
    );
}

#[test]
fn editor_image_sends_the_original_bytes() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.err("editor_image", json!({})),
        "this window is not an editor"
    );
    h.edit(&seeded.invoice_path());
    assert_eq!(
        h.bytes("editor_image", json!({})),
        fs::read(seeded.invoice_path()).unwrap()
    );
    fs::remove_file(seeded.invoice_path()).unwrap();
    assert_starts_with(
        &h.err("editor_image", json!({})),
        &format!("could not open {}: ", seeded.invoice_path().display()),
    );
}

#[test]
fn words_are_not_read_from_a_picture_another_app_has_changed() {
    let h = Harness::new();
    let seeded = h.seed();
    let path = seeded.invoice_path();
    h.edit(&path);
    let shown = h.bytes("editor_image", json!({}));
    let words = h.ok("editor_words", json!({}));
    assert_ne!(words, json!([]));

    write_png(&path, 30, 20);
    for command in ["editor_words", "editor_faces"] {
        assert_starts_with(
            &h.err(command, json!({})),
            "Another app has changed this picture.",
        );
    }
    fs::write(&path, shown).unwrap();
    assert_eq!(
        h.app.state::<EditorState>().check_still_shown(LABEL, &path),
        Ok(())
    );
}

#[test]
fn editor_add_image_file_copies_the_image_beside_the_capture() {
    let h = Harness::new();
    let seeded = h.seed();
    let dropped = h.dir.path().join("logo.png");
    write_png(&dropped, 3, 2);
    assert_eq!(
        h.err(
            "editor_add_image_file",
            json!({ "path": dropped.to_string_lossy() })
        ),
        "this window is not an editor"
    );
    h.edit(&seeded.invoice_path());
    let name = h.ok(
        "editor_add_image_file",
        json!({ "path": dropped.to_string_lossy() }),
    );
    let name = name.as_str().expect("the copy's file name");
    assert!(
        name.starts_with("logo-") && name.ends_with(".png"),
        "unexpected name {name}"
    );
    let assets = capture::assets_dir(&seeded.invoice_path());
    assert_eq!(
        fs::read(assets.join(name)).unwrap(),
        fs::read(&dropped).unwrap()
    );
    assert_eq!(
        h.bytes("editor_asset_image", json!({ "name": name })),
        fs::read(&dropped).unwrap()
    );

    let text = h.dir.path().join("notes.txt");
    fs::write(&text, "not an image").unwrap();
    assert_eq!(
        h.err(
            "editor_add_image_file",
            json!({ "path": text.to_string_lossy() })
        ),
        "the image must be a PNG, JPEG, WebP or GIF image"
    );
    let missing = h.dir.path().join("missing.png");
    assert_starts_with(
        &h.err(
            "editor_add_image_file",
            json!({ "path": missing.to_string_lossy() }),
        ),
        &format!("could not open {}: ", missing.display()),
    );
    assert_eq!(fs::read_dir(&assets).unwrap().count(), 1);
}

#[test]
fn library_asset_image_reads_only_the_shots_own_images() {
    let h = Harness::new();
    let seeded = h.seed();
    let assets = capture::assets_dir(&seeded.invoice_path());
    fs::create_dir_all(&assets).unwrap();
    fs::copy(seeded.plain_path(), assets.join("logo.png")).unwrap();
    assert_eq!(
        h.bytes(
            "library_asset_image",
            json!({ "id": seeded.invoice, "name": "logo.png" })
        ),
        fs::read(seeded.plain_path()).unwrap()
    );
    assert_eq!(
        h.err(
            "library_asset_image",
            json!({ "id": seeded.plain, "name": "logo.png" })
        ),
        "the added image is missing"
    );
    let outside = format!("..{}plain.png", std::path::MAIN_SEPARATOR);
    assert_eq!(
        h.err(
            "library_asset_image",
            json!({ "id": seeded.invoice, "name": outside })
        ),
        "not an image added to this capture"
    );
}

#[test]
fn library_annotations_say_whether_an_unchanged_pointer_shows() {
    let h = Harness::new();
    let seeded = h.seed();
    h.ok("set_show_pointer", json!({ "enabled": true }));
    let read = h.ok("library_annotations", json!({ "id": seeded.invoice }));
    assert_eq!(read["showPointer"], true);
}

#[test]
fn library_annotations_give_a_capture_without_a_scale_the_windows_own() {
    let h = Harness::new();
    let seeded = h.seed();
    let read = h.ok("library_annotations", json!({ "id": seeded.plain }));
    assert_eq!(read["scaleFactor"], 1.0);
}

#[test]
fn editor_asset_image_reads_only_the_captures_own_images() {
    let h = Harness::new();
    let seeded = h.seed();
    assert_eq!(
        h.err("editor_asset_image", json!({ "name": "logo.png" })),
        "this window is not an editor"
    );
    h.edit(&seeded.invoice_path());
    assert_eq!(
        h.err("editor_asset_image", json!({ "name": "missing.png" })),
        "the added image is missing"
    );
    let outside = format!("..{}plain.png", std::path::MAIN_SEPARATOR);
    assert_eq!(
        h.err("editor_asset_image", json!({ "name": outside })),
        "not an image added to this capture"
    );
    assert_eq!(
        h.err(
            "editor_asset_image",
            json!({ "name": seeded.plain_path().to_string_lossy() })
        ),
        "not an image added to this capture"
    );
    assert_invalid_arg(
        &h.err("editor_asset_image", json!({})),
        "editor_asset_image",
        "name",
    );
}

#[test]
fn editor_backdrop_image_reads_only_images() {
    let h = Harness::new();
    let picked = h.dir.path().join("backdrop.png");
    write_png(&picked, 5, 5);
    assert_eq!(
        h.bytes(
            "editor_backdrop_image",
            json!({ "path": picked.to_string_lossy() })
        ),
        fs::read(&picked).unwrap()
    );
    let text = h.dir.path().join("backdrop.txt");
    fs::write(&text, "not an image").unwrap();
    assert_eq!(
        h.err(
            "editor_backdrop_image",
            json!({ "path": text.to_string_lossy() })
        ),
        "the backdrop image must be a PNG, JPEG, WebP or GIF image"
    );
    let missing = h.dir.path().join("missing.png");
    assert_starts_with(
        &h.err(
            "editor_backdrop_image",
            json!({ "path": missing.to_string_lossy() }),
        ),
        &format!("could not open {}: ", missing.display()),
    );
}

#[test]
fn save_backdrop_preset_image_refuses_a_missing_file() {
    let h = Harness::new();
    let missing = h.dir.path().join("missing.png");
    let message = h.err(
        "save_backdrop_preset_image",
        json!({ "path": missing.to_string_lossy() }),
    );
    assert_starts_with(&message, &format!("could not open {}: ", missing.display()));
}

fn not_found(cmd: &str) -> String {
    format!("Command {cmd} not found")
}

#[test]
fn an_unknown_command_is_not_found() {
    let h = Harness::new();
    assert_eq!(
        h.err("no_such_command", json!({})),
        not_found("no_such_command")
    );
}

#[test]
fn byte_commands_reach_their_handler() {
    let h = Harness::new();
    for cmd in crate::BYTE_COMMANDS {
        let message = h.err(cmd, json!({}));
        assert_ne!(
            message,
            not_found(cmd),
            "{cmd} was not routed to its handler"
        );
    }
}

#[test]
fn webcam_segment_sends_a_mask_for_the_frame_it_is_sent() {
    let h = Harness::new();
    let frame_size = segmentation::FRAME_SIZE as u32;
    let frame = RgbaImage::from_pixel(frame_size, frame_size, image::Rgba([90, 120, 80, 255]));
    let mask = match h.call(
        "webcam_segment",
        InvokeBody::Raw(frame.into_raw()),
        HeaderMap::new(),
    ) {
        Ok(InvokeResponseBody::Raw(bytes)) => bytes,
        other => panic!("webcam_segment did not send bytes: {other:?}"),
    };
    assert_eq!(
        mask.len(),
        segmentation::FRAME_SIZE * segmentation::FRAME_SIZE
    );

    match h.invoke_raw("webcam_segment", vec![0; 16], HeaderMap::new()) {
        Err(Value::String(message)) => assert!(message.contains("not 16 bytes"), "{message}"),
        other => panic!("webcam_segment did not refuse a short frame: {other:?}"),
    }
    assert_eq!(
        h.err("webcam_segment", json!({})),
        "expected the frame's bytes"
    );
}

#[test]
fn recording_waveform_refuses_unknown_sources_and_waits_for_ffmpeg() {
    use crate::recording_editor::RecordingEditorState;
    let h = Harness::new();
    let recordings = h.default_save_folder().join(RECORDINGS_DIR);
    let own = recordings.join("clip.mp4");
    fs::create_dir_all(&recordings).unwrap();
    fs::write(&own, b"video bytes").unwrap();
    h.app
        .state::<RecordingEditorState>()
        .register(LABEL, &own, &recordings)
        .unwrap();

    let args = |file: &str| json!({ "fileName": file, "audio": 0 });
    assert!(
        h.err("recording_waveform", args("elsewhere.mp4"))
            .contains("is not a recording in the recordings folder")
    );
    assert!(
        h.err("recording_waveform", args("../clip.mp4"))
            .contains("is not a recording")
    );
    assert!(
        h.err("recording_waveform", args("clip.mp4"))
            .contains("ffmpeg is not ready yet")
    );
}

#[test]
fn recording_pictures_refuse_unknown_sources_and_waits_for_ffmpeg() {
    use crate::recording_editor::RecordingEditorState;
    let h = Harness::new();
    let recordings = h.default_save_folder().join(RECORDINGS_DIR);
    let own = recordings.join("clip.mp4");
    fs::create_dir_all(&recordings).unwrap();
    fs::write(&own, b"video bytes").unwrap();
    h.app
        .state::<RecordingEditorState>()
        .register(LABEL, &own, &recordings)
        .unwrap();

    assert!(
        h.err("recording_filmstrip", json!({ "fileName": "../clip.mp4" }))
            .contains("is not a recording")
    );
    assert!(
        h.err("recording_filmstrip", json!({ "fileName": "clip.mp4" }))
            .contains("ffmpeg is not ready yet")
    );
    assert!(
        h.err(
            "recording_frame",
            json!({ "fileName": "../clip.mp4", "atMs": 0 })
        )
        .contains("is not a recording")
    );
    assert!(
        h.err(
            "recording_frame",
            json!({ "fileName": "clip.mp4", "atMs": 0 })
        )
        .contains("ffmpeg is not ready yet")
    );
}

#[test]
fn recording_choices_lists_the_librarys_recordings_that_can_be_joined() {
    use crate::recording_editor::RecordingEditorState;
    let h = Harness::new();
    let save_folder = h.default_save_folder();
    let recordings = save_folder.join(RECORDINGS_DIR);
    let own = recordings.join("2026-03").join("clip.mp4");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::write(&own, b"video bytes").unwrap();
    let elsewhere = save_folder.join("elsewhere.mp4");
    fs::write(&elsewhere, b"video bytes").unwrap();
    assert!(!h.err("recording_choices", json!({})).is_empty());

    h.app
        .state::<RecordingEditorState>()
        .register(LABEL, &own, &recordings)
        .unwrap();
    assert_eq!(h.ok("recording_choices", json!({})), json!([]));
    library::record_recording(h.app.handle(), &elsewhere, 4000);
    library::record_recording(h.app.handle(), &own, 12_000);

    let listed = h.ok("recording_choices", json!({}));
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["source"], "2026-03/clip.mp4");
    assert_eq!(listed[0]["durationMs"], 12_000);
}

#[test]
fn overlay_opaque_requires_an_open_session_for_the_calling_window() {
    use crate::overlay::OverlayState;
    let h = Harness::new();

    assert_eq!(h.err("overlay_opaque", json!({})), "no capture in progress");

    h.app
        .state::<OverlayState>()
        .seed_open_session(&["overlay-other"]);
    assert_eq!(
        h.err("overlay_opaque", json!({})),
        "this window is not a capture overlay"
    );

    #[cfg(not(target_os = "macos"))]
    {
        h.app.state::<OverlayState>().seed_open_session(&[LABEL]);
        assert_eq!(h.ok("overlay_opaque", json!({})), Value::Null);
        assert_eq!(h.ok("overlay_opaque", json!({})), Value::Null);
    }
}

#[test]
fn no_other_capture_starts_over_a_running_scrolling_capture() {
    use crate::{
        actions::{self, Action},
        overlay, scroll,
    };
    let h = Harness::new();
    let app = h.app.handle();
    let was_held_back = scroll::seed_running(app);
    for action in [
        Action::Region,
        Action::Window,
        Action::Screen,
        Action::Monitor(0),
        Action::Repeat,
        Action::Text,
        Action::Colour,
        Action::Record,
        Action::AllInOne,
        Action::Steps,
        Action::Scroll,
    ] {
        actions::start(app, action);
        assert!(was_held_back(), "{action:?}");
        actions::start_from_hotkey(app, action);
        assert!(was_held_back(), "{action:?} from its hotkey");
        assert!(!overlay::is_open(app), "{action:?}");
    }
    assert!(overlay::timed_capture_blocked(app));
    assert!(was_held_back());
}

#[test]
fn the_open_window_shows_updates_when_asked_and_stays_as_it_is_on_reopen() {
    use crate::windows;
    use tauri::Listener;
    let h = Harness::new();
    let app = h.app.handle();
    WebviewWindowBuilder::new(app, windows::MAIN_LABEL, WebviewUrl::default())
        .build()
        .unwrap();
    let (send, views) = std::sync::mpsc::channel();
    app.listen_any(windows::MAIN_NAVIGATE_EVENT, move |event| {
        let _ = send.send(event.payload().to_owned());
    });

    windows::reopen(app).unwrap();
    assert!(views.try_iter().next().is_none());

    windows::show_updates(app).unwrap();
    assert_eq!(views.try_iter().collect::<Vec<_>>(), [r#""updates""#]);
}

fn pinned_capture() -> (Harness, i64, PathBuf) {
    let h = Harness::new();
    let folder = h.default_save_folder();
    seed_capture(&folder, "Pinned.png");
    let path = folder.join(ORIGINALS_DIR).join("Pinned.png");
    let id = h
        .app
        .state::<LibraryState>()
        .add_capture(&path)
        .expect("the capture is added")
        .id;
    crate::pin::register(h.app.handle(), LABEL, &path, false, (8, 6), (8.0, 6.0));
    (h, id, path)
}

#[test]
fn a_pin_follows_its_capture_when_it_is_renamed() {
    let (h, id, old) = pinned_capture();
    h.ok("library_rename", json!({ "id": id, "name": "Renamed" }));
    let renamed = h
        .app
        .state::<LibraryState>()
        .lock()
        .get(id)
        .expect("the renamed capture")
        .path;
    assert_ne!(renamed, old);
    h.ok("pin_edit", json!({}));
    let editors = h.app.state::<EditorState>();
    assert!(editors.label_for(&renamed).is_some());
}

#[test]
fn a_pin_keeps_its_image_and_explains_annotate_once_its_capture_is_deleted() {
    let (h, id, path) = pinned_capture();
    let shown = h.bytes("pin_image", json!({}));
    h.app
        .state::<LibraryState>()
        .lock()
        .delete(id)
        .expect("the capture is deleted");
    assert!(!path.exists());
    assert_eq!(h.bytes("pin_image", json!({})), shown);
    assert_eq!(
        h.err("pin_edit", json!({})),
        "This capture is no longer in the Library."
    );
}

fn describe_with(h: &Harness, enabled: bool, endpoint: &str) {
    h.ok(
        "set_preferences",
        json!({ "preferences": {
            "afterCapture": "nothing",
            "copyToClipboard": false,
            "ai": {
                "enabled": enabled,
                "automaticDescriptions": true,
                "provider": "endpoint",
                "endpoint": endpoint,
                "model": "vision",
            },
        } }),
    );
}

#[test]
fn a_step_capture_follows_the_ai_settings_while_it_runs() {
    use crate::ai::tests::{Reply, serve};

    let reply = || Reply::Chat(r#"{"description": "Click Save."}"#.into());
    let h = Harness::new();
    let (old, new) = (serve(vec![reply(), reply()]), serve(vec![reply()]));
    describe_with(&h, true, &old.endpoint);
    let (steps, received) = std::sync::mpsc::channel();
    let app = h.app.handle().clone();
    let guide = h.dir.path().join("guide.json");
    let describing =
        std::thread::spawn(move || crate::steps::describe_test_steps(&app, &guide, received));

    steps.send(vec![1]).unwrap();
    wait_for("the first step", || old.requests().len() == 1);
    describe_with(&h, true, &new.endpoint);
    steps.send(vec![2]).unwrap();
    wait_for("the new provider", || new.requests().len() == 1);
    describe_with(&h, false, &new.endpoint);
    steps.send(vec![3]).unwrap();
    drop(steps);
    describing.join().unwrap();
    assert_eq!((old.requests().len(), new.requests().len()), (1, 1));
}

#[test]
fn a_drawn_capture_reaches_whoever_asked_for_it_and_its_window_goes() {
    let h = Harness::new();
    let app = h.app.handle();
    let expected = crate::drawing::expect_test_picture(app, LABEL);
    h.invoke_raw("drawing_done", vec![1, 2], HeaderMap::new())
        .unwrap();
    assert_eq!(expected.recv_timeout(WAIT).unwrap(), Ok(vec![1, 2]));
    let expected = crate::drawing::expect_test_picture(app, LABEL);
    h.ok("drawing_failed", json!({ "message": "no" }));
    assert_eq!(expected.recv_timeout(WAIT).unwrap(), Err("no".into()));
    assert!(!h.err("drawing_done", json!({})).is_empty());

    assert_eq!(
        crate::drawing::test_picture(app, 1),
        Err("it took too long".into())
    );
    assert!(
        !app.webview_windows()
            .keys()
            .any(|label| label.starts_with(crate::drawing::LABEL_PREFIX))
    );
}
