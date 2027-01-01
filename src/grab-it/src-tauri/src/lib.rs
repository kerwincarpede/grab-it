#[macro_use]
mod log;

mod actions;
mod agent;
mod ai;
mod ai_cli;
mod annotate;
mod audio;
mod autostart;
mod away;
mod capture;
mod clear_background;
mod cli;
mod clipboard_sound;
mod closing;
mod codes;
mod commands;
mod compositor;
mod control;
#[cfg(target_os = "linux")]
mod desktop_keys;
mod drawing;
mod editor;
mod editor_size;
mod export_frames;
mod faces;
mod feedback;
mod ffmpeg;
mod file_clipboard;
mod filmstrip;
mod fragments;
mod frame_overlays;
mod frames;
#[cfg(target_os = "windows")]
mod freeze;
mod gif_writer;
mod guide_export;
mod hotkeys;
mod hub;
mod input;
mod joins;
mod keyboard_layout;
mod keychain;
mod library;
mod media;
mod net;
mod noise;
mod ocr;
mod ocr_tiles;
mod ocr_vision;
mod ocr_windows;
mod overlay;
#[cfg(target_os = "macos")]
mod panel;
mod permissions;
mod picture;
mod pin;
mod pixel_format;
mod pixel_rows;
mod pointer;
#[cfg(target_os = "linux")]
mod portal;
mod printscreen;
mod quick;
mod record;
mod record_bar;
mod record_frame;
mod recording_editor;
mod recording_picker;
mod recording_player;
mod recording_suggest;
mod rt;
mod save_dialog;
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
mod unfinished;
mod unspaced;
mod update;
mod waveform;
#[cfg(target_os = "linux")]
mod web_process;
mod webcam;
mod whole_file;
mod windows;
#[cfg(target_os = "linux")]
mod x11_damage;
#[cfg(target_os = "linux")]
mod x11_focus;
#[cfg(target_os = "linux")]
mod x11_hotkeys;
#[cfg(target_os = "linux")]
mod x11_monitors;
#[cfg(target_os = "linux")]
mod x11_shm;
#[cfg(target_os = "linux")]
mod x11_windows;
mod zoom;

#[cfg(test)]
mod ipc_tests;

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
    pub use crate::recording_editor::{Composer, ExportPlan, export_silent_clip};
    #[cfg(target_os = "linux")]
    pub use crate::screen::capture_monitors_xcap;
    pub use crate::screen::{MonitorInfo, capture_monitor, capture_monitors, monitors};
    pub use crate::screencapturekit::bgra_rows_to_rgba;
    pub use crate::search::SearchQuery;
    #[cfg(target_os = "linux")]
    pub use crate::x11_shm::{
        ByteOrder, DISABLE_SHM_ENV, PixelLayout, X11ShmCapturer, decode_zpixmap,
    };
    pub use crate::zoom::{View, draw_view};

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

    pub fn ocr_models_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(crate::ocr::MODELS_DIR)
    }

    pub fn face_models_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(crate::faces::MODELS_DIR)
    }

    pub fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    pub fn rescan(library: &mut Library, save_folder: &Path) -> LibraryResult<RescanReport> {
        let known = library.known()?;
        let scan = crate::library::scan_files(&known, save_folder, None)?;
        library.apply(&scan)
    }
}

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use tauri::{App, Builder, Manager, RunEvent, ipc::Invoke};

use rt::{AppHandle, Rt};

use settings::{SETTINGS_FILE, Settings, SettingsStore};

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn share_heaps_between_threads() {
    const HEAPS: libc::c_int = 2;
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, HEAPS);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let args = cli::arguments(std::env::args_os()).unwrap_or_else(|err| {
        cli::report(&err);
        std::process::exit(2);
    });
    if let Some(code) = cli::run_command(&args) {
        std::process::exit(code);
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    share_heaps_between_threads();
    let caller_dir = cli::caller_dir();
    let open_target = cli::requested_target(&args, &caller_dir).unwrap_or_else(|err| {
        cli::report(&err);
        None
    });
    let own_dir = cli::enter_caller_dir(open_target.as_ref(), &caller_dir);

    let builder = Builder::<Rt>::new()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            second_launch(app, &args, Path::new(&cwd));
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol(
            recording_editor::VIDEO_SCHEME,
            |ctx, request, responder| {
                let app = ctx.app_handle().clone();
                let label = ctx.webview_label().to_owned();
                std::thread::spawn(move || {
                    let response = recording_editor::serve_video(&app, &label, &request);
                    #[cfg(target_os = "macos")]
                    {
                        let _ = app.run_on_main_thread(move || responder.respond(response));
                    }
                    #[cfg(not(target_os = "macos"))]
                    responder.respond(response);
                });
            },
        );
    #[cfg(target_os = "linux")]
    let builder = builder
        .plugin(recording_player::plays_files())
        .plugin(web_process::outlived_by_windows())
        .register_uri_scheme_protocol(recording_player::PAGE_SCHEME, |ctx, request| {
            recording_player::serve_page(ctx.app_handle(), &request)
        });
    #[cfg(target_os = "macos")]
    let builder = builder.menu(tray::app_menu);
    let app = manage_states(builder)
        .invoke_handler(invoke_handler())
        .setup(move |app| {
            let mut store = open_settings(app)?;
            #[cfg(target_os = "macos")]
            app.set_activation_policy(if store.get().show_in_dock {
                tauri::ActivationPolicy::Regular
            } else {
                tauri::ActivationPolicy::Accessory
            });

            let hotkeys = store.get().hotkeys.clone();
            let records_mp4 = store.get().recording.format == settings::RecordingFormat::Mp4;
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
            update::note_appimage_version(
                &data_dir,
                &app.package_info().version,
                std::env::var_os("APPIMAGE").as_deref(),
            );
            app.manage(library::open_for_app(&data_dir));
            let describing = commands::lock(&app.state::<commands::SettingsState>())
                .get()
                .preferences
                .ai
                .clone();
            ai::skip_found_captures(app.handle(), &describing);

            let handle = app.handle();
            #[cfg(not(target_os = "linux"))]
            handle.plugin(hotkeys::plugin())?;
            hotkeys::start(handle, &hotkeys);
            autostart::repair(handle);
            ocr::start(handle, ocr::models_dir(&app.path().resource_dir()?));
            ocr::remove_downloaded_models(&data_dir);
            app.manage(faces::FaceState::new(faces::models_dir(
                &app.path().resource_dir()?,
            )));
            app.manage(segmentation::SegmentationState::new(
                segmentation::models_dir(&app.path().resource_dir()?),
            ));
            unfinished::clear_abandoned_in_background(&data_dir);
            ffmpeg::start(handle, data_dir.clone(), records_mp4);
            ai::start(handle);
            storage::start(handle, library::current_save_folder(handle));
            pin::clear_stale(handle);
            tray::create(handle)?;
            #[cfg(target_os = "linux")]
            record::finish_on_sigterm(handle);
            #[cfg(target_os = "macos")]
            tray::finish_on_terminate(handle);
            update::start(handle);
            control::start(handle);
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
    if let Some(dir) = own_dir
        && let Err(err) = std::env::set_current_dir(&dir)
    {
        eprintln!("Grab-it: could not return to {}: {err}", dir.display());
    }

    app.run(|app, event| match event {
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => {
            quick::settle_deletion(app);
            #[cfg(target_os = "linux")]
            file_clipboard::hand_over();
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if let Err(err) = windows::reopen(app) {
                eprintln!("Grab-it: {err}");
            }
        }
        _ => {}
    });
}

fn manage_states(builder: Builder<Rt>) -> Builder<Rt> {
    builder
        .manage(overlay::OverlayState::default())
        .manage(overlay::SpareState::default())
        .manage(overlay::LastRegionState::default())
        .manage(quick::QuickState::default())
        .manage(pin::PinState::default())
        .manage(drawing::DrawingState::default())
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
        .manage(closing::ClosingState::default())
}

fn invoke_handler() -> impl Fn(Invoke<Rt>) -> bool + Send + Sync + 'static {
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

macro_rules! byte_commands {
    ($($module:ident :: $command:ident),* $(,)?) => {
        const BYTE_COMMANDS: &[&str] = &[$(stringify!($command)),*];

        fn byte_handler() -> impl Fn(Invoke<Rt>) -> bool + Send + Sync + 'static {
            tauri::generate_handler![$($module::$command),*]
        }
    };
}

byte_commands![
    quick::quick_thumbnail,
    quick::quick_image,
    quick::quick_asset_image,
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
    library::library_asset_image,
    library::library_save_thumbnail,
    recording_editor::recording_export,
    recording_suggest::recording_audition,
    waveform::recording_waveform,
    filmstrip::recording_filmstrip,
    filmstrip::recording_frame,
    steps::guide_image,
    steps::guide_asset_image,
    webcam::webcam_segment,
    drawing::drawing_done,
];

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
            commands::reload_api_key,
            commands::set_retention,
            commands::set_last_export_folder,
            commands::remember_scroll_by_hand,
            commands::set_agent_access,
            commands::set_update_channel,
            agent::agent_skill_status,
            agent::install_agent_skill,
            closing::edits_saved,
            hub::hub_capture,
            hotkeys::effective_hotkeys,
            hotkeys::hotkey_problems,
            hub::hub_monitors,
            hub::hub_open,
            hub::hub_check_updates,
            hub::hub_quit,
            hub::hub_hide,
            hub::hub_activity,
            save_dialog::choose_export_file,
            quick::quick_info,
            quick::quick_hovered,
            quick::quick_edits,
            quick::quick_action,
            quick::quick_drag,
            windows::window_position_ignored,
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
            steps_bar::steps_bar_taken,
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
            overlay::overlay_confirm_elsewhere,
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
            recording_player::recording_probe,
            recording_editor::recording_info,
            recording_editor::recording_save_edits,
            recording_editor::recording_source,
            recording_editor::recording_pick_source,
            recording_picker::recording_choices,
            recording_editor::recording_save_subtitles,
            recording_suggest::recording_pauses,
            transcribe::recording_transcribe_model,
            transcribe::recording_transcript,
            transcribe::recording_transcribe_cancel,
            transcribe::recording_transcribe,
            library::library_unopened,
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
            storage::library_note_typing,
            search::library_search,
            search::library_filter_options,
            ocr::ocr_status,
            drawing::drawing_failed,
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
        .dangerously_cast_bigints_to_number()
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

fn second_launch(app: &AppHandle, args: &[String], cwd: &Path) {
    let target = match cli::second_launch_target(args, cwd) {
        Ok(Some(target)) => target,
        Ok(None) => return,
        Err(err) => {
            eprintln!("Grab-it: {err}");
            return;
        }
    };
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(err) = windows::open(&app, target) {
            eprintln!("Grab-it: {err}");
        }
    });
}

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

    fn bindings_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/app/bindings.ts")
    }

    fn write_bindings(path: &Path) {
        specta_builder()
            .export(
                specta_typescript::Typescript::default().header(
                    "// Generated from the Rust commands by `npm run bindings`. Do not edit.",
                ),
                path,
            )
            .expect("export the TypeScript bindings");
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
