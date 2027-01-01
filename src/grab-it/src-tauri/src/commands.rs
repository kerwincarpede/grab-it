use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{Emitter, Manager, State};

use crate::rt::AppHandle;
use crate::{
    hotkeys::{self, Hotkeys},
    settings::{
        BackdropPreset, EditorPreferences, PreferencesUpdate, SaveLayout, Settings, SettingsStore,
        UpdateChannel,
    },
};

pub type SettingsState = Mutex<SettingsStore>;

pub fn lock(state: &SettingsState) -> MutexGuard<'_, SettingsStore> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[tauri::command]
#[specta::specta]
pub fn get_settings(state: State<'_, SettingsState>) -> Settings {
    lock(&state).get().clone()
}

#[tauri::command]
#[specta::specta]
pub fn set_save_folder(
    path: String,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    let settings = lock(&state)
        .set_save_folder(&path)
        .map_err(|err| err.to_string())?;
    crate::library::rescan_in_background(&app, settings.save_folder.clone());
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn set_save_layout(
    layout: SaveLayout,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    lock(&state)
        .set_save_layout(layout)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_copy_sound(
    enabled: bool,
    state: State<'_, SettingsState>,
    preference: State<'_, crate::clipboard_sound::Preference>,
) -> Result<Settings, String> {
    let mut store = lock(&state);
    let settings = store
        .set_copy_sound(enabled)
        .map_err(|err| err.to_string())?;
    preference.set(settings.copy_sound);
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn set_copy_sound_volume(
    volume: u32,
    state: State<'_, SettingsState>,
    preference: State<'_, crate::clipboard_sound::Preference>,
) -> Result<Settings, String> {
    let mut store = lock(&state);
    let settings = store
        .set_copy_sound_volume(volume)
        .map_err(|err| err.to_string())?;
    preference.set_volume(settings.copy_sound_volume);
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn set_preferences(
    preferences: PreferencesUpdate,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    let mut store = lock(&state);
    let before = store.get().preferences.ai.clone();
    let settings = store
        .set_preferences(preferences)
        .map_err(|err| err.to_string())?;
    crate::ai::settings_saved(&app, &before, &settings.preferences.ai);
    if before.enabled != settings.preferences.ai.enabled {
        let _ = app.emit(SETTINGS_CHANGED_EVENT, ());
    }
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn set_appearance(
    appearance: crate::settings::Appearance,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    let settings = lock(&state)
        .set_appearance(appearance)
        .map_err(|err| err.to_string())?;
    crate::windows::apply_zoom(&app, settings.appearance.zoom());
    crate::hub::resize(&app);
    Ok(settings)
}

pub const SETTINGS_CHANGED_EVENT: &str = "settings-changed";

pub fn retry_api_key(app: &AppHandle, after: std::time::Duration) {
    let Some(state) = app.try_state::<SettingsState>() else {
        return;
    };
    let Some(unread) = lock(&state).unread_key(after) else {
        return;
    };
    let read = unread.read();
    if lock(&state).key_read(&unread, read) {
        let _ = app.emit(SETTINGS_CHANGED_EVENT, ());
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn reload_api_key(app: AppHandle, state: State<'_, SettingsState>) -> Settings {
    let before = lock(&state).get().preferences.ai.clone();
    retry_api_key(&app, std::time::Duration::ZERO);
    let settings = lock(&state).get().clone();
    crate::ai::settings_saved(&app, &before, &settings.preferences.ai);
    settings
}

pub const APPEARANCE_CHANGED_EVENT: &str = "appearance-changed";

#[tauri::command]
#[specta::specta]
pub fn step_text_size(
    step: crate::settings::TextSizeStep,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    let settings = {
        let mut store = lock(&state);
        let appearance = store.get().appearance;
        let next = appearance.stepped(step);
        if next == appearance {
            return Ok(store.get().clone());
        }
        store.set_appearance(next).map_err(|err| err.to_string())?
    };
    crate::windows::apply_zoom(&app, settings.appearance.zoom());
    let _ = app.emit(APPEARANCE_CHANGED_EVENT, settings.appearance);
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn set_recording(
    recording: crate::settings::RecordingSettings,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    let (before, settings) = {
        let mut store = lock(&state);
        let before = store.get().recording.clone();
        let settings = store
            .set_recording(recording)
            .map_err(|err| err.to_string())?;
        (before, settings)
    };
    crate::record::settings_changed(&app, &before, &settings.recording);
    if settings.recording.format == crate::settings::RecordingFormat::Mp4 {
        crate::ffmpeg::prepare_in_background(&app);
    }
    let _ = app.emit(SETTINGS_CHANGED_EVENT, ());
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn set_retention(
    retention: crate::settings::Retention,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    lock(&state)
        .set_retention(retention)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_show_in_dock(
    enabled: bool,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    let settings = lock(&state)
        .set_show_in_dock(enabled)
        .map_err(|err| err.to_string())?;
    crate::windows::apply_dock_icon(&app, enabled);
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn remember_scroll_by_hand(
    by_hand: bool,
    state: State<'_, SettingsState>,
) -> Result<(), String> {
    lock(&state)
        .set_scroll_by_hand(by_hand)
        .map(|_| ())
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_last_export_folder(
    folder: std::path::PathBuf,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    if !folder.is_absolute() {
        return Err("Choose an absolute export folder.".into());
    }
    lock(&state)
        .set_last_export_folder(folder)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_agent_access(
    enabled: bool,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    let settings = lock(&state)
        .set_agent_access(enabled)
        .map_err(|err| err.to_string())?;
    if !enabled {
        crate::agent::access_turned_off(&app);
    }
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn set_update_channel(
    channel: UpdateChannel,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    if crate::update::installing(&app) {
        return Err("Wait for the update to finish installing, then switch.".into());
    }
    let mut store = lock(&state);
    let was = store.get().update_channel;
    let settings = store
        .set_update_channel(channel)
        .map_err(|err| err.to_string())?;
    drop(store);
    if was != channel {
        crate::update::channel_switched(&app);
    }
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub fn get_editor_preferences(state: State<'_, SettingsState>) -> EditorPreferences {
    lock(&state).get().editor.clone()
}

#[tauri::command]
#[specta::specta]
pub fn set_editor_preferences(
    before: EditorPreferences,
    preferences: EditorPreferences,
    state: State<'_, SettingsState>,
) -> Result<EditorPreferences, String> {
    lock(&state)
        .set_editor_preferences(&before, preferences)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_backdrop_presets(
    presets: Vec<BackdropPreset>,
    state: State<'_, SettingsState>,
) -> Result<Vec<BackdropPreset>, String> {
    lock(&state)
        .set_backdrop_presets(presets)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_favorite_colors(
    colors: Vec<String>,
    state: State<'_, SettingsState>,
) -> Result<Vec<String>, String> {
    lock(&state)
        .set_favorite_colors(colors)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_auto_backdrop(
    enabled: bool,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    lock(&state)
        .set_auto_backdrop(enabled)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_show_pointer(
    enabled: bool,
    state: State<'_, SettingsState>,
) -> Result<Settings, String> {
    lock(&state)
        .set_show_pointer(enabled)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn dismiss_ai_notice(state: State<'_, SettingsState>) -> Result<Settings, String> {
    lock(&state)
        .dismiss_ai_notice()
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn open_target(target: String, app: AppHandle) -> Result<(), String> {
    let target = crate::cli::parse_open_target(["grab-it", "--open", target.as_str()])
        .map_err(|err| err.to_string())?
        .ok_or("nothing to open")?;
    std::thread::spawn(move || {
        if let Err(err) = crate::windows::open(&app, target) {
            eprintln!("Grab-it: {err}");
        }
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn get_autostart(app: AppHandle) -> Result<bool, String> {
    crate::autostart::is_enabled(&app)
}

#[tauri::command]
#[specta::specta]
pub fn set_autostart(enabled: bool, app: AppHandle) -> Result<bool, String> {
    crate::autostart::set(&app, enabled)?;
    crate::autostart::is_enabled(&app)
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HotkeysUpdate {
    pub settings: Settings,
    pub warnings: Vec<String>,
}

#[tauri::command]
#[specta::specta]
pub fn set_hotkeys(
    hotkeys: Hotkeys,
    app: AppHandle,
    state: State<'_, SettingsState>,
) -> Result<HotkeysUpdate, String> {
    let settings = lock(&state)
        .set_hotkeys(&hotkeys)
        .map_err(|err| err.to_string())?;
    let warnings = hotkeys::apply(&app, &settings.hotkeys);
    Ok(HotkeysUpdate { settings, warnings })
}
