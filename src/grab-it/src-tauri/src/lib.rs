mod actions;
mod agent;
mod ai;
mod ai_cli;
mod annotate;
mod audio;
mod capture;
mod cli;
mod clipboard_sound;
mod codes;
mod commands;
mod control;
mod editor;
mod faces;
mod feedback;
mod ffmpeg;
mod file_clipboard;
mod frame_overlays;
mod frames;
#[cfg(target_os = "windows")]
mod freeze;
mod guide_export;
mod hotkeys;
mod hub;
mod input;
mod keychain;
mod library;
mod media;
mod net;
mod noise;
mod ocr;
mod ocr_vision;
mod ocr_windows;
mod overlay;
#[cfg(target_os = "macos")]
mod panel;
mod permissions;
mod pin;
mod pixel_format;
mod pointer;
#[cfg(target_os = "linux")]
mod portal;
mod printscreen;
mod quick;
mod record;
mod record_bar;
mod record_frame;
mod recording_editor;
mod recording_suggest;
mod rt;
mod screen;
mod screencapturekit;
mod scroll;
mod scroll_bar;
mod search;
mod segmentation;
mod settings;
mod steps;
mod steps_bar;
mod stitch;
mod storage;
mod tidy;
mod timer_bar;
mod transcribe;
mod tray;
mod update;
mod waveform;
mod webcam;
mod windows;
#[cfg(target_os = "linux")]
mod x11_shm;
mod zoom;

#[cfg(test)]
mod ipc_tests;

/// What the criterion benches in `benches/` time. Only built with the
/// `bench` feature, so the app's modules stay private in release builds.
#[cfg(feature = "bench")]
pub mod bench {
    use std::path::{Path, PathBuf};

    pub use crate::capture::{CaptureMode, Foreground, Rect, Tile, bgra_to_rgba, crop, stitch};
    pub use crate::codes::decode as decode_codes;
    pub use crate::faces::Faces;
    pub use crate::ffmpeg::{
        Video, VideoSpec, X264, choose_encoder, executable_name, find_in, system_dirs, video_size,
    };
    pub use crate::frame_overlays::Overlays;
    #[cfg(target_os = "linux")]
    pub use crate::frames::open_without_shm;
    pub use crate::frames::{FrameSource, Grabbed, open as open_frames};
    pub use crate::input::{InputEvent, InputKind};
    pub use crate::library::{
        Library, LibraryResult, PreparedShot, RescanReport, Shot, ShotKind, ensure_thumbnail,
        export_shot, prepare_capture, thumb_path,
    };
    pub use crate::ocr::Ocr;
    pub use crate::overlay::encode_for_page;
    pub use crate::pixel_format::{ColorOrder, FrameConverter, NativeFrame, PixelFormat};
    pub use crate::pointer::{CursorImage, draw_cursor};
    pub use crate::record::{Controls as RecordControls, record_gif, record_gif_paced};
    #[cfg(target_os = "linux")]
    pub use crate::screen::capture_monitors_xcap;
    pub use crate::screen::{MonitorInfo, capture_monitor, capture_monitors, monitors};
    pub use crate::screencapturekit::bgra_rows_to_rgba;
    pub use crate::search::SearchQuery;
    #[cfg(target_os = "linux")]
    pub use crate::x11_shm::{
        ByteOrder, DISABLE_SHM_ENV, PixelLayout, X11ShmCapturer, decode_zpixmap,
    };

    /// Saves the benchmark's fixture with the default flat layout.
    pub fn save_capture(
        save_folder: &Path,
        image: &image::RgbaImage,
        mode: CaptureMode,
        foreground: &Foreground,
        scale_factor: Option<f64>,
        time: chrono::DateTime<chrono::Local>,
    ) -> Result<crate::capture::SavedCapture, crate::capture::SaveError> {
        crate::capture::save_capture(
            &crate::media::SaveDestination::flat(save_folder),
            image,
            mode,
            foreground,
            scale_factor,
            time,
        )
    }

    /// Saves a capture and prepares its Library entry (including thumbnail),
    /// matching the hot path of `actions::save`.
    pub fn save_and_prepare_capture(
        save_folder: &Path,
        image: &image::RgbaImage,
        mode: CaptureMode,
        foreground: &Foreground,
        scale_factor: Option<f64>,
        time: chrono::DateTime<chrono::Local>,
    ) -> Result<(crate::capture::SavedCapture, PreparedShot), String> {
        let (saved, meta, png_bytes) = crate::capture::save_capture_encoded(
            &crate::media::SaveDestination::flat(save_folder),
            image,
            mode,
            foreground,
            scale_factor,
            None,
            time,
        )
        .map_err(|err| err.to_string())?;
        let prepared = crate::library::prepare_capture_from_image(
            &saved.path,
            image,
            &meta,
            png_bytes.len() as u64,
        )
        .map_err(|err| err.to_string())?;
        Ok((saved, prepared))
    }

    /// The OCR models as the app bundles them.
    pub fn ocr_models_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(crate::ocr::MODELS_DIR)
    }

    /// The face model as the app bundles it.
    pub fn face_models_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(crate::faces::MODELS_DIR)
    }

    /// A file in `tests/fixtures/`, which the tests use too.
    pub fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    /// Brings `library` up to date with `save_folder`, as
    /// `LibraryState::rescan` does without ffmpeg, in one thread.
    pub fn rescan(library: &mut Library, save_folder: &Path) -> LibraryResult<RescanReport> {
        let known = library.known()?;
        let scan = crate::library::scan_files(&known, save_folder, None)?;
        library.apply(&scan)
    }
}

use std::{path::PathBuf, sync::Mutex};

use tauri::{App, Builder, Manager, RunEvent, ipc::Invoke};

use rt::{AppHandle, Rt};

use settings::{SETTINGS_FILE, Settings, SettingsStore};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // `grab-it shot` and the other subcommands talk to the running Grab-it
    // and exit, before the single-instance plugin could hand them to it.
    if let Some(code) = cli::run_command(std::env::args()) {
        std::process::exit(code);
    }
    let open_target = cli::parse_open_target(std::env::args()).unwrap_or_else(|err| {
        eprintln!("Grab-it: {err}");
        None
    });

    let builder = Builder::<Rt>::new()
        // Registered first, as the plugin asks: a second launch hands its
        // arguments to the running Grab-it and exits, so `grab-it --open
        // region` works as a desktop shortcut or a script.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            second_launch(app, args);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        // The recording editor plays recordings from here, a range at a time.
        .register_asynchronous_uri_scheme_protocol(
            recording_editor::VIDEO_SCHEME,
            |ctx, request, responder| {
                let app = ctx.app_handle().clone();
                let label = ctx.webview_label().to_owned();
                std::thread::spawn(move || {
                    let response = recording_editor::serve_video(&app, &label, &request);
                    // WebKit on macOS hands a reply made on another thread
                    // to the main thread, and raises there if the player
                    // has cancelled the request meanwhile, as it often does
                    // on play and seek: an exception nothing catches, which
                    // quits Grab-it. Replying on the main thread lets wry
                    // see the cancellation first and drop the reply.
                    #[cfg(target_os = "macos")]
                    {
                        let _ = app.run_on_main_thread(move || responder.respond(response));
                    }
                    #[cfg(not(target_os = "macos"))]
                    responder.respond(response);
                });
            },
        );
    let app = manage_states(builder)
        .invoke_handler(invoke_handler())
        .setup(move |app| {
            let mut store = open_settings(app)?;
            // macOS: a Dock icon that opens the Grab-it window, unless the
            // user keeps Grab-it in the menu bar only.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(if store.get().show_in_dock {
                tauri::ActivationPolicy::Regular
            } else {
                tauri::ActivationPolicy::Accessory
            });

            let hotkeys = store.get().hotkeys.clone();
            let records_mp4 = store.get().recording.format == settings::RecordingFormat::Mp4;
            // A tray app shows nothing when it starts, so the very first
            // launch opens a short welcome with the hotkeys.
            let first_run = store.is_first_run();
            if first_run && let Err(err) = store.finish_first_run() {
                eprintln!("Grab-it: could not write the settings file: {err}");
            }
            app.manage(clipboard_sound::Preference::new(
                store.get().copy_sound,
                store.get().copy_sound_volume,
            ));
            app.manage(Mutex::new(store));
            let data_dir = app.path().app_data_dir()?;
            let restore_library =
                update::take_library_restore(&data_dir, &app.package_info().version);
            app.manage(library::open_for_app(&data_dir));

            let handle = app.handle();
            if uses_hotkey_plugin() {
                handle.plugin(hotkeys::plugin())?;
            }
            hotkeys::start(handle, &hotkeys);
            // Reads captures waiting for OCR with the bundled models. Earlier
            // versions downloaded them into the app data directory instead.
            ocr::start(handle, ocr::models_dir(&app.path().resource_dir()?));
            ocr::remove_downloaded_models(&data_dir);
            // Finds faces for the editor's Blur private details, loading the
            // bundled model the first time it is used.
            app.manage(faces::FaceState::new(faces::models_dir(
                &app.path().resource_dir()?,
            )));
            // Separates the person in the webcam bubble from the room, for
            // its backgrounds, loading the bundled model the first time.
            app.manage(segmentation::SegmentationState::new(
                segmentation::models_dir(&app.path().resource_dir()?),
            ));
            // Has ffmpeg ready to record MP4, downloading it the first time.
            ffmpeg::start(handle, data_dir.clone(), records_mp4);
            // Describes captures with a vision model, once turned on. With
            // Claude Code or Codex installed, its thread first turns
            // describing on once for a user who never turned it on.
            ai::start(handle);
            // Picks up captures added while Grab-it was not running, then
            // removes items older than their Keep setting, and again daily.
            storage::start(handle, library::current_save_folder(handle));
            pin::clear_stale(handle);
            tray::create(handle)?;
            // Offers newer releases from GitHub.
            update::start(handle);
            // Answers the grab-it command line, while Settings allows it.
            control::start(handle);
            // Has a capture overlay loaded and waiting, so the first
            // selection appears as fast as any other.
            overlay::prewarm_later(handle);
            if let Some(target) = startup_target(
                open_target,
                || first_run || permissions_need_welcome(handle),
                restore_library,
            ) {
                windows::open(handle, target)?;
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Grab-it");

    app.run(|app, event| {
        // Only macOS uses the handle, for the Dock icon below.
        #[cfg(not(target_os = "macos"))]
        let _ = app;
        match event {
            // Closing the last window keeps Grab-it running in the tray.
            // Only an explicit exit (the tray's Quit) carries an exit code.
            RunEvent::ExitRequested {
                code: None, api, ..
            } => api.prevent_exit(),
            // Clicking the Dock icon with no window open shows the Grab-it window.
            #[cfg(target_os = "macos")]
            RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } => {
                if let Err(err) = windows::show_library(app) {
                    eprintln!("Grab-it: {err}");
                }
            }
            _ => {}
        }
    });
}

/// The states the commands share from the start, before `setup` adds the
/// ones that need the app's folders. The IPC tests manage the same ones.
fn manage_states(builder: Builder<Rt>) -> Builder<Rt> {
    builder
        .manage(overlay::OverlayState::default())
        .manage(overlay::SpareState::default())
        .manage(overlay::LastRegionState::default())
        .manage(quick::QuickState::default())
        .manage(pin::PinState::default())
        .manage(record::RecordState::default())
        .manage(scroll::ScrollState::default())
        .manage(scroll_bar::ScrollBarStore::default())
        .manage(record_bar::RecordBarState::default())
        .manage(hotkeys::HotkeyState::default())
        .manage(editor::EditorState::default())
        .manage(recording_editor::RecordingEditorState::default())
        .manage(transcribe::TranscribeState::default())
        .manage(update::UpdateState::default())
        .manage(hub::HubState::default())
}

/// Every command the app's pages can call. The IPC tests build the same
/// handler, so a command they call is the one the app ships, routed the
/// same way: the typed commands through tauri-specta ([`specta_builder`]),
/// the byte ones through a plain handler ([`byte_commands!`]).
fn invoke_handler() -> impl Fn(Invoke<Rt>) -> bool + Send + Sync + 'static {
    // The builder's handler borrows it, so the closure keeps the builder and
    // asks it for the handler on each call, which only clones an `Arc`.
    let typed = specta_builder();
    let bytes = byte_handler();
    move |invoke| {
        if BYTE_COMMANDS.contains(&invoke.message.command()) {
            bytes(invoke)
        } else {
            typed.invoke_handler()(invoke)
        }
    }
}

/// Declares the byte commands once, as [`BYTE_COMMANDS`] and
/// [`byte_handler`], so the name list that routes an invoke can never
/// disagree with the handler that runs it.
macro_rules! byte_commands {
    ($($module:ident :: $command:ident),* $(,)?) => {
        /// The commands that send or receive raw bytes (`tauri::ipc::Response`
        /// or a `tauri::ipc::Request` body). Specta cannot describe them, so
        /// they skip the generated bindings and their callers type them by
        /// hand.
        const BYTE_COMMANDS: &[&str] = &[$(stringify!($command)),*];

        /// The handler for [`BYTE_COMMANDS`].
        fn byte_handler() -> impl Fn(Invoke<Rt>) -> bool + Send + Sync + 'static {
            tauri::generate_handler![$($module::$command),*]
        }
    };
}

byte_commands![
    quick::quick_thumbnail,
    pin::pin_image,
    pin::editor_pin,
    overlay::overlay_image,
    editor::editor_image,
    editor::editor_backdrop_image,
    editor::editor_asset_image,
    editor::editor_copy,
    editor::editor_export,
    library::library_thumbnail,
    library::library_image,
    library::library_save_thumbnail,
    recording_editor::recording_export,
    recording_suggest::recording_audition,
    waveform::recording_waveform,
    steps::guide_image,
    webcam::webcam_segment,
];

/// Every command except the byte ones, as tauri-specta sees them. The app
/// registers its handler, and the `export_bindings` test writes
/// `src/app/bindings.ts` from it, so the page's types follow the Rust
/// signatures.
fn specta_builder() -> tauri_specta::Builder<Rt> {
    tauri_specta::Builder::<Rt>::new()
        .commands(tauri_specta::collect_commands![
            commands::get_settings,
            commands::set_save_folder,
            commands::set_save_layout,
            commands::set_hotkeys,
            commands::set_preferences,
            commands::set_copy_sound,
            commands::set_copy_sound_volume,
            clipboard_sound::preview_copy_sound,
            commands::get_editor_preferences,
            commands::set_editor_preferences,
            commands::set_auto_backdrop,
            commands::set_show_pointer,
            commands::set_backdrop_presets,
            commands::set_favorite_colors,
            commands::dismiss_ai_notice,
            commands::open_target,
            commands::get_autostart,
            commands::set_autostart,
            commands::set_show_in_dock,
            commands::set_appearance,
            commands::step_text_size,
            commands::set_recording,
            commands::set_retention,
            commands::set_last_export_folder,
            commands::remember_scroll_by_hand,
            commands::set_agent_access,
            commands::set_update_channel,
            agent::agent_skill_status,
            agent::install_agent_skill,
            hub::hub_capture,
            hotkeys::effective_hotkeys,
            hub::hub_monitors,
            hub::hub_open,
            hub::hub_check_updates,
            hub::hub_quit,
            hub::hub_hide,
            hub::hub_activity,
            quick::quick_info,
            quick::quick_action,
            quick::quick_drag,
            pin::pin_info,
            pin::pin_zoom,
            pin::pin_lock,
            pin::pin_nudge,
            pin::pin_copy,
            pin::pin_edit,
            pin::pin_close,
            record::record_stop,
            scroll::scroll_done,
            scroll::scroll_cancel,
            scroll_bar::scroll_bar_state,
            record::record_pause,
            record::record_mute,
            record::record_webcam,
            record::record_discard,
            record::record_restart,
            record::record_start_now,
            record::record_bar_status,
            record::record_bar_level,
            record_bar::record_bar_fit,
            record_bar::record_bar_reset,
            record_bar::record_bar_remember,
            steps_bar::steps_bar_stop,
            timer_bar::timer_bar_cancel,
            timer_bar::timer_bar_start_now,
            webcam::known_cameras,
            webcam::remember_cameras,
            ffmpeg::ffmpeg_status,
            ffmpeg::ffmpeg_retry,
            audio::recording_microphones,
            audio::recording_system_audio,
            audio::setup_level_start,
            audio::setup_level_stop,
            audio::setup_level,
            hotkeys::pause_hotkeys,
            hotkeys::resume_hotkeys,
            overlay::overlay_info,
            overlay::overlay_show_toolbar,
            overlay::overlay_bench_config,
            overlay::overlay_bench_log,
            overlay::overlay_opaque,
            overlay::overlay_ready,
            overlay::overlay_finish,
            overlay::overlay_choose,
            overlay::overlay_hold,
            overlay::overlay_held_elsewhere,
            overlay::overlay_cancel,
            overlay::overlay_scroll_docs,
            editor::editor_info,
            editor::editor_step,
            editor::editor_add_image_file,
            editor::editor_add_clipboard_image,
            editor::save_backdrop_preset_image,
            editor::editor_save_annotations,
            editor::editor_words,
            editor::editor_faces,
            annotate::editor_annotate,
            recording_editor::recording_export_cancel,
            recording_editor::recording_info,
            recording_editor::recording_save_edits,
            recording_editor::recording_source,
            recording_editor::recording_pick_source,
            recording_editor::recording_save_subtitles,
            recording_suggest::recording_pauses,
            transcribe::recording_transcribe_model,
            transcribe::recording_transcript,
            transcribe::recording_transcribe_cancel,
            transcribe::recording_transcribe,
            library::library_list,
            library::library_set_tags,
            search::library_sidebar,
            library::library_remove_ai_tag,
            library::library_set_notes,
            library::library_set_keep,
            library::library_delete,
            library::library_trash,
            library::library_rename,
            library::library_duplicate,
            library::library_open_with,
            library::library_open_with_supported,
            library::library_open,
            library::library_copy,
            library::library_annotations,
            library::library_copy_file,
            library::library_export,
            library::library_text,
            library::library_words,
            library::library_shot_id,
            library::library_copy_text,
            library::library_pin,
            library::library_reveal,
            library::library_open_folder,
            library::library_open_external,
            library::library_copy_path,
            library::library_play,
            storage::library_storage,
            storage::library_clean_up,
            storage::library_stop_clean_up,
            search::library_search,
            search::library_filter_options,
            ocr::ocr_status,
            ai::ai_status,
            ai::ai_redescribe,
            ai::ai_clear,
            ai::ai_redescribe_all,
            ai::ai_cancel,
            ai::ai_test_connection,
            ai::ai_list_models,
            ai::ai_capture_count,
            ai::ai_clis,
            update::update_status,
            update::update_check,
            update::update_install,
            update::update_later,
            permissions::permission_status,
            permissions::accessibility_status,
            permissions::accessibility_open_settings,
            permissions::permission_request_all,
            permissions::permission_prime_capture,
            permissions::permission_finish,
            permissions::permission_restart,
            permissions::permission_open_settings,
            printscreen::printscreen_conflict,
            printscreen::printscreen_fix,
            printscreen::printscreen_open_settings,
            steps::guide_info,
            steps::guide_save,
            steps::guide_open_editor,
            steps::guide_export,
            steps::guide_copy,
        ])
        // serde sends u64 and i64 as JSON numbers, which is what the page
        // reads; library ids and sizes stay well below 2^53.
        .dangerously_cast_bigints_to_number()
        // Adds `MockCommandHandlers`, the argument and result types of each
        // command, which src/test/mockCommands.ts types the tests' fake
        // backend with. The app never calls the generated mocks, so the
        // bundler drops them.
        .mocks()
}

fn startup_target(
    requested: Option<cli::OpenTarget>,
    needs_welcome: impl FnOnce() -> bool,
    restore_library: bool,
) -> Option<cli::OpenTarget> {
    requested.or_else(|| {
        if needs_welcome() {
            Some(cli::OpenTarget::Welcome)
        } else {
            restore_library.then_some(cli::OpenTarget::Library)
        }
    })
}

/// Runs what a second launch asked for in this, the running, instance.
/// Without `--open` it shows the Library, so launching Grab-it again from
/// the applications menu visibly does something.
fn second_launch(app: &AppHandle, args: Vec<String>) {
    let target = match cli::parse_open_target(args) {
        Ok(target) => target.unwrap_or(cli::OpenTarget::Library),
        Err(err) => {
            eprintln!("Grab-it: {err}");
            return;
        }
    };
    let app = app.clone();
    // Off the main thread: opening a window from this callback would
    // deadlock on Windows.
    std::thread::spawn(move || {
        if let Err(err) = windows::open(&app, target) {
            eprintln!("Grab-it: {err}");
        }
    });
}

/// macOS: the Welcome window opens on its Permissions page while Screen
/// Recording is not allowed, and reopens after Allow all's restart to finish
/// setup. Other systems need no permission.
fn permissions_need_welcome(app: &AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    {
        permissions::should_open_welcome(&permissions::status(app))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        false
    }
}

/// Wayland binds hotkeys through the GlobalShortcuts portal instead of the
/// global-shortcut plugin, which only works on X11, Windows and macOS.
fn uses_hotkey_plugin() -> bool {
    #[cfg(target_os = "linux")]
    {
        !portal::is_wayland()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

fn open_settings(app: &App<Rt>) -> tauri::Result<SettingsStore> {
    let paths = app.path();
    let pictures = paths
        .picture_dir()
        .or_else(|_| paths.home_dir().map(|home| home.join("Pictures")))
        .unwrap_or_else(|_| PathBuf::from("Pictures"));
    let file = paths.app_data_dir()?.join(SETTINGS_FILE);
    Ok(SettingsStore::open(file, Settings::defaults(&pictures)))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{BYTE_COMMANDS, cli::OpenTarget, specta_builder, startup_target};

    /// The checked-in TypeScript bindings the page imports.
    fn bindings_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/app/bindings.ts")
    }

    /// Writes the bindings from the Rust signatures. `npm run bindings` runs
    /// it, so it is ignored by a plain `cargo test`.
    fn write_bindings(path: &Path) {
        specta_builder()
            .export(
                specta_typescript::Typescript::default().header(
                    "// Generated from the Rust commands by `npm run bindings`. Do not edit.",
                ),
                path,
            )
            .expect("export the TypeScript bindings");
        // The exporter leaves spaces at the ends of some lines, which `git
        // diff --check` refuses.
        let text = std::fs::read_to_string(path).expect("read the bindings");
        let mut clean = text
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n");
        clean.push('\n');
        std::fs::write(path, clean).expect("write the bindings");
    }

    #[test]
    #[ignore = "writes src/app/bindings.ts; run it with `npm run bindings`"]
    fn export_bindings() {
        write_bindings(&bindings_path());
    }

    #[test]
    fn bindings_are_up_to_date() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let fresh = dir.path().join("bindings.ts");
        write_bindings(&fresh);
        // A Windows checkout may turn the file's line endings into CRLF.
        let read = |path: &Path| {
            std::fs::read_to_string(path)
                .unwrap_or_default()
                .replace("\r\n", "\n")
        };
        assert!(
            read(&fresh) == read(&bindings_path()),
            "src/app/bindings.ts is out of date with the Rust commands: \
             run `npm run bindings` in src/grab-it and commit the result"
        );
    }

    #[test]
    fn byte_commands_are_not_in_the_bindings() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("bindings.ts");
        write_bindings(&path);
        let bindings = std::fs::read_to_string(path).expect("read the bindings");
        for command in BYTE_COMMANDS {
            assert!(
                !bindings.contains(&format!("\"{command}\"")),
                "{command} sends bytes, so it belongs in the plain handler only"
            );
        }
    }

    #[test]
    fn only_a_tray_start_can_restore_the_library() {
        for restore in [false, true] {
            assert_eq!(
                startup_target(
                    Some(OpenTarget::Settings),
                    || panic!("explicit request"),
                    restore
                ),
                Some(OpenTarget::Settings)
            );
            assert_eq!(
                startup_target(None, || true, restore),
                Some(OpenTarget::Welcome)
            );
        }
        assert_eq!(
            startup_target(None, || false, true),
            Some(OpenTarget::Library)
        );
        assert_eq!(startup_target(None, || false, false), None);
    }
}
