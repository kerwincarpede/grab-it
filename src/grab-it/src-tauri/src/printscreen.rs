use std::str::FromStr;

use tauri::{Manager, State};
use tauri_plugin_global_shortcut::{Code, Shortcut};

use crate::commands::{SettingsState, lock};
use crate::hotkeys::Hotkeys;
use crate::rt::AppHandle;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const SETTINGS_URI: &str = "ms-settings:easeofaccess-keyboard";

pub fn is_bare_print_screen(accelerator: &str) -> bool {
    Shortcut::from_str(accelerator.trim())
        .is_ok_and(|shortcut| shortcut.key == Code::PrintScreen && shortcut.mods.is_empty())
}

pub fn uses_bare_print_screen(hotkeys: &Hotkeys) -> bool {
    hotkeys
        .entries()
        .iter()
        .any(|(_, _, accelerator)| is_bare_print_screen(accelerator))
}

const WINDOWS_11_BUILD: u32 = 22000;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn setting_on(value: Option<u32>, build: u32) -> bool {
    match value {
        Some(value) => value == 1,
        None => build >= WINDOWS_11_BUILD,
    }
}

fn conflicts(windows_setting_on: bool, hotkeys: &Hotkeys) -> bool {
    windows_setting_on && uses_bare_print_screen(hotkeys)
}

fn saved_hotkeys(state: &State<'_, SettingsState>) -> Hotkeys {
    lock(state).get().hotkeys.clone()
}

#[cfg(target_os = "windows")]
mod win {
    use windows::{
        Win32::{
            Foundation::{ERROR_SUCCESS, LPARAM, WPARAM},
            System::Registry::{
                HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
                RegGetValueW, RegSetKeyValueW,
            },
            UI::WindowsAndMessaging::{
                HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
            },
        },
        core::{PCWSTR, w},
    };

    const KEY: PCWSTR = w!("Control Panel\\Keyboard");
    const VALUE: PCWSTR = w!("PrintScreenKeyForSnippingEnabled");
    const VERSION_KEY: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    const BUILD_VALUE: PCWSTR = w!("CurrentBuildNumber");

    const BROADCAST_TIMEOUT_MS: u32 = 2000;

    pub fn setting_value() -> Option<u32> {
        let mut data: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut data).cast()),
                Some(&raw mut size),
            )
        };
        (result == ERROR_SUCCESS).then_some(data)
    }

    pub fn build() -> u32 {
        let mut data = [0u16; 32];
        let mut size = std::mem::size_of_val(&data) as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                VERSION_KEY,
                BUILD_VALUE,
                RRF_RT_REG_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&raw mut size),
            )
        };
        if result != ERROR_SUCCESS {
            return 0;
        }
        let len = data
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(data.len());
        String::from_utf16_lossy(&data[..len])
            .trim()
            .parse()
            .unwrap_or(0)
    }

    pub fn turn_off() -> Result<(), String> {
        let data: u32 = 0;
        let result = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                REG_DWORD.0,
                Some((&raw const data).cast()),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if result != ERROR_SUCCESS {
            return Err(format!(
                "Could not change the Windows setting (error {}).",
                result.0
            ));
        }
        let _ = unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                BROADCAST_TIMEOUT_MS,
                None,
            )
        };
        Ok(())
    }
}

fn windows_setting_on() -> bool {
    #[cfg(target_os = "windows")]
    {
        setting_on(win::setting_value(), win::build())
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[tauri::command]
#[specta::specta]
pub fn printscreen_conflict(state: State<'_, SettingsState>) -> bool {
    conflicts(windows_setting_on(), &saved_hotkeys(&state))
}

#[tauri::command(async)]
#[specta::specta]
pub fn printscreen_fix(app: AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    win::turn_off()?;
    Ok(conflicts(
        windows_setting_on(),
        &saved_hotkeys(&app.state::<SettingsState>()),
    ))
}

#[tauri::command]
#[specta::specta]
pub fn printscreen_open_settings(app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener()
            .open_url(SETTINGS_URI, None::<&str>)
            .map_err(|err| format!("Could not open Windows Settings: {err}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bare_print_screen_matches() {
        assert!(is_bare_print_screen("PrintScreen"));
        assert!(is_bare_print_screen(" PrintScreen "));
        assert!(!is_bare_print_screen("Alt+PrintScreen"));
        assert!(!is_bare_print_screen("Ctrl+Alt+PrintScreen"));
        assert!(!is_bare_print_screen("Shift+PrintScreen"));
        assert!(!is_bare_print_screen("Cmd+Shift+2"));
        assert!(!is_bare_print_screen(""));
        assert!(!is_bare_print_screen("not a key"));
    }

    fn windows_defaults() -> Hotkeys {
        Hotkeys {
            all_in_one: "Ctrl+Alt+PrintScreen".into(),
            region: "PrintScreen".into(),
            window: "Alt+PrintScreen".into(),
            screen: "Ctrl+PrintScreen".into(),
            text: "Shift+PrintScreen".into(),
            colour: "Ctrl+Shift+PrintScreen".into(),
            library: "Alt+Shift+PrintScreen".into(),
            steps: "Ctrl+Alt+Shift+PrintScreen".into(),
            scroll: String::new(),
            record_pause: String::new(),
            record_stop: String::new(),
            record: String::new(),
        }
    }

    #[test]
    fn a_written_value_is_taken_as_it_is() {
        assert!(setting_on(Some(1), 22631));
        assert!(setting_on(Some(1), 19045));
        assert!(!setting_on(Some(0), 22631));
        assert!(!setting_on(Some(0), 19045));
    }

    #[test]
    fn a_missing_value_is_on_from_windows_11_and_off_on_windows_10() {
        assert!(setting_on(None, 22000));
        assert!(setting_on(None, 26100));
        assert!(!setting_on(None, 21999));
        assert!(!setting_on(None, 19045));
        assert!(!setting_on(None, 0));
    }

    #[test]
    fn the_windows_defaults_conflict_while_the_setting_is_on() {
        assert!(conflicts(true, &windows_defaults()));
        assert!(!conflicts(false, &windows_defaults()));
    }

    #[test]
    fn combinations_with_print_screen_do_not_conflict() {
        let hotkeys = Hotkeys {
            region: "Ctrl+Shift+R".into(),
            ..windows_defaults()
        };
        assert!(!conflicts(true, &hotkeys));
    }

    #[test]
    fn a_bare_print_screen_on_any_hotkey_conflicts() {
        let hotkeys = Hotkeys {
            region: "Ctrl+Shift+R".into(),
            scroll: "PrintScreen".into(),
            ..windows_defaults()
        };
        assert!(conflicts(true, &hotkeys));
    }
}
