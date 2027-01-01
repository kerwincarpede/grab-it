use std::sync::atomic::AtomicBool;

use serde::Serialize;
use tauri::Manager;

use crate::rt::AppHandle;
use crate::{
    commands::{SettingsState, lock},
    settings::PermissionSetup,
};

#[cfg(target_os = "macos")]
pub fn ensure_screen_capture(app: &AppHandle) -> bool {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }

    const SETTINGS_URL: &str = Permission::ScreenRecording.settings_url();

    if unsafe { CGPreflightScreenCaptureAccess() } {
        return true;
    }
    let _ = unsafe { CGRequestScreenCaptureAccess() };

    app.dialog()
        .message(
            "Grab-it needs the Screen Recording permission to capture your screen.\n\n\
             Turn on Grab-it under Privacy & Security → Screen Recording, then try again. \
             macOS may ask you to restart Grab-it.",
        )
        .title("Allow screen recording")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Open System Settings".into(),
            "Not Now".into(),
        ))
        .show(|open| {
            if open && let Err(err) = std::process::Command::new("open").arg(SETTINGS_URL).spawn() {
                eprintln!("Grab-it: could not open System Settings: {err}");
            }
        });
    false
}

#[cfg(not(target_os = "macos"))]
pub fn ensure_screen_capture(_app: &AppHandle) -> bool {
    true
}

#[cfg(target_os = "macos")]
const MICROPHONE_PROMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

#[cfg(target_os = "macos")]
pub fn ensure_microphone(app: &AppHandle) -> bool {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    const SETTINGS_URL: &str = Permission::Microphone.settings_url();

    let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
        return false;
    };
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
    if status == AVAuthorizationStatus::Authorized {
        return true;
    }
    if status == AVAuthorizationStatus::NotDetermined {
        let (sender, answer) = std::sync::mpsc::channel();
        let handler = RcBlock::new(move |granted: Bool| {
            let _ = sender.send(granted.as_bool());
        });
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &handler) };
        return answer
            .recv_timeout(MICROPHONE_PROMPT_TIMEOUT)
            .unwrap_or(false);
    }

    app.dialog()
        .message(
            "Grab-it needs the Microphone permission to record sound with your screen.\n\n\
             Turn on Grab-it under Privacy & Security → Microphone, then record again. \
             Until then, recordings are saved without sound.",
        )
        .title("Allow the microphone")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Open System Settings".into(),
            "Not Now".into(),
        ))
        .show(|open| {
            if open && let Err(err) = std::process::Command::new("open").arg(SETTINGS_URL).spawn() {
                eprintln!("Grab-it: could not open System Settings: {err}");
            }
        });
    false
}

#[cfg(not(target_os = "macos"))]
pub fn ensure_microphone(_app: &AppHandle) -> bool {
    true
}

#[cfg(target_os = "macos")]
pub fn ensure_input_monitoring(app: &AppHandle) -> bool {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightListenEventAccess() -> bool;
        fn CGRequestListenEventAccess() -> bool;
    }

    const SETTINGS_URL: &str = Permission::InputMonitoring.settings_url();

    if unsafe { CGPreflightListenEventAccess() } {
        return true;
    }
    if unsafe { CGRequestListenEventAccess() } {
        return true;
    }

    app.dialog()
        .message(
            "Grab-it needs the Input Monitoring permission to show your clicks and \
             keystrokes in recordings.\n\n\
             Turn on Grab-it under Privacy & Security → Input Monitoring, then record again. \
             macOS may ask you to restart Grab-it. Until then, recordings are saved \
             without clicks or keystrokes.",
        )
        .title("Allow input monitoring")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Open System Settings".into(),
            "Not Now".into(),
        ))
        .show(|open| {
            if open && let Err(err) = std::process::Command::new("open").arg(SETTINGS_URL).spawn() {
                eprintln!("Grab-it: could not open System Settings: {err}");
            }
        });
    false
}

#[cfg(not(target_os = "macos"))]
pub fn ensure_input_monitoring(_app: &AppHandle) -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    ScreenRecording,
    InputMonitoring,
    Microphone,
    Camera,
}

impl Permission {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub const fn settings_url(self) -> &'static str {
        match self {
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            Self::InputMonitoring => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
            Self::Microphone => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
            }
            Self::Camera => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum Access {
    Allowed,
    Off,
    NotAsked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PermissionStatus {
    pub screen_recording: Access,
    pub input_monitoring: Access,
    pub microphone: Access,
    pub camera: Access,
    pub resume: bool,
    pub asked_this_launch: bool,
}

impl PermissionStatus {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    const ALL_ALLOWED: Self = Self {
        screen_recording: Access::Allowed,
        input_monitoring: Access::Allowed,
        microphone: Access::Allowed,
        camera: Access::Allowed,
        resume: false,
        asked_this_launch: false,
    };
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn should_open_welcome(status: &PermissionStatus) -> bool {
    status.screen_recording != Access::Allowed || status.resume
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
static ASKED_THIS_LAUNCH: AtomicBool = AtomicBool::new(false);

fn setup(app: &AppHandle) -> PermissionSetup {
    lock(&app.state::<SettingsState>()).get().permissions
}

fn save_setup(app: &AppHandle, change: impl FnOnce(&mut PermissionSetup)) {
    let state = app.state::<SettingsState>();
    let mut store = lock(&state);
    let mut next = store.get().permissions;
    change(&mut next);
    if let Err(err) = store.set_permission_setup(next) {
        eprintln!("Grab-it: could not write the settings file: {err}");
    }
}

pub fn status(app: &AppHandle) -> PermissionStatus {
    let setup = setup(app);
    #[cfg(target_os = "macos")]
    {
        let cg = |granted: bool| match (granted, setup.asked) {
            (true, _) => Access::Allowed,
            (false, true) => Access::Off,
            (false, false) => Access::NotAsked,
        };
        PermissionStatus {
            screen_recording: cg(mac::screen_recording_granted()),
            input_monitoring: cg(mac::input_monitoring_granted()),
            microphone: mac::media_access(mac::Media::Audio),
            camera: mac::media_access(mac::Media::Video),
            resume: setup.resume,
            asked_this_launch: ASKED_THIS_LAUNCH.load(std::sync::atomic::Ordering::Relaxed),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = setup;
        PermissionStatus::ALL_ALLOWED
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_av_foundation::{
        AVAuthorizationStatus, AVCaptureDevice, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo,
    };

    use super::Access;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
        fn CGPreflightListenEventAccess() -> bool;
        fn CGRequestListenEventAccess() -> bool;
    }

    const PROMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

    #[derive(Clone, Copy)]
    pub enum Media {
        Audio,
        Video,
    }

    fn media_type(media: Media) -> Option<&'static AVMediaType> {
        unsafe {
            match media {
                Media::Audio => AVMediaTypeAudio,
                Media::Video => AVMediaTypeVideo,
            }
        }
    }

    pub fn screen_recording_granted() -> bool {
        unsafe { CGPreflightScreenCaptureAccess() }
    }

    pub fn input_monitoring_granted() -> bool {
        unsafe { CGPreflightListenEventAccess() }
    }

    pub fn request_screen_and_input() {
        unsafe {
            if !CGPreflightScreenCaptureAccess() {
                let _ = CGRequestScreenCaptureAccess();
            }
            if !CGPreflightListenEventAccess() {
                let _ = CGRequestListenEventAccess();
            }
        }
    }

    pub fn media_access(media: Media) -> Access {
        let Some(kind) = media_type(media) else {
            return Access::Off;
        };
        let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(kind) };
        if status == AVAuthorizationStatus::Authorized {
            Access::Allowed
        } else if status == AVAuthorizationStatus::NotDetermined {
            Access::NotAsked
        } else {
            Access::Off
        }
    }

    pub fn request_media(media: Media) {
        if media_access(media) != Access::NotAsked {
            return;
        }
        let Some(kind) = media_type(media) else {
            return;
        };
        let (sender, answer) = std::sync::mpsc::channel();
        let handler = RcBlock::new(move |granted: Bool| {
            let _ = sender.send(granted.as_bool());
        });
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(kind, &handler) };
        let _ = answer.recv_timeout(PROMPT_TIMEOUT);
    }

    pub fn prime_capture() {
        use std::ffi::c_void;

        use objc2_core_foundation::{CGPoint, CGRect, CGSize};

        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGWindowListCreateImage(
                bounds: CGRect,
                list_option: u32,
                window_id: u32,
                image_option: u32,
            ) -> *mut c_void;
            fn CGImageRelease(image: *mut c_void);
        }

        const ON_SCREEN_ONLY: u32 = 1 << 0;
        const NULL_WINDOW_ID: u32 = 0;
        const IMAGE_DEFAULT: u32 = 0;

        if !screen_recording_granted() {
            return;
        }
        let pixel = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: 1.0,
                height: 1.0,
            },
        };
        unsafe {
            let image =
                CGWindowListCreateImage(pixel, ON_SCREEN_ONLY, NULL_WINDOW_ID, IMAGE_DEFAULT);
            CGImageRelease(image);
        }
    }
}

pub fn request_all(app: &AppHandle) -> PermissionStatus {
    #[cfg(target_os = "macos")]
    {
        save_setup(app, |setup| setup.resume = true);
        ASKED_THIS_LAUNCH.store(true, std::sync::atomic::Ordering::Relaxed);
        mac::request_media(mac::Media::Audio);
        mac::request_media(mac::Media::Video);
        save_setup(app, |setup| setup.asked = true);
        mac::request_screen_and_input();
    }
    status(app)
}

#[tauri::command]
#[specta::specta]
pub fn permission_status(app: AppHandle) -> PermissionStatus {
    status(&app)
}

#[tauri::command]
#[specta::specta]
pub async fn permission_request_all(app: AppHandle) -> Result<PermissionStatus, String> {
    tauri::async_runtime::spawn_blocking(move || request_all(&app))
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn permission_prime_capture() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "macos")]
        mac::prime_capture();
    })
    .await
    .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn permission_finish(app: AppHandle) {
    save_setup(&app, |setup| setup.resume = false);
}

#[tauri::command(async)]
#[specta::specta]
pub fn permission_restart(app: AppHandle) {
    crate::closing::save_windows(&app);
    app.restart();
}

#[tauri::command]
#[specta::specta]
pub fn permission_open_settings(permission: Permission) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(permission.settings_url())
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Could not open System Settings: {err}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = permission;
        Ok(())
    }
}

pub fn accessibility_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "ApplicationServices", kind = "framework")]
        unsafe extern "C" {
            fn AXIsProcessTrusted() -> bool;
        }
        unsafe { AXIsProcessTrusted() }
    }
    #[cfg(not(target_os = "macos"))]
    true
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const ACCESSIBILITY_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

#[tauri::command]
#[specta::specta]
pub fn accessibility_status() -> bool {
    accessibility_trusted()
}

#[tauri::command]
#[specta::specta]
pub fn accessibility_open_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(ACCESSIBILITY_SETTINGS_URL)
            .status()
            .map_err(|err| format!("could not open System Settings: {err}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING_ASKED: PermissionStatus = PermissionStatus {
        screen_recording: Access::NotAsked,
        input_monitoring: Access::NotAsked,
        microphone: Access::NotAsked,
        camera: Access::NotAsked,
        resume: false,
        asked_this_launch: false,
    };

    #[test]
    fn welcome_opens_while_nothing_was_asked() {
        assert!(should_open_welcome(&NOTHING_ASKED));
    }

    #[test]
    fn welcome_stays_shut_once_everything_is_allowed() {
        assert!(!should_open_welcome(&PermissionStatus::ALL_ALLOWED));
    }

    #[test]
    fn welcome_opens_while_screen_recording_is_off() {
        let status = PermissionStatus {
            screen_recording: Access::Off,
            ..PermissionStatus::ALL_ALLOWED
        };
        assert!(should_open_welcome(&status));
    }

    #[test]
    fn welcome_opens_while_screen_recording_was_never_asked() {
        let status = PermissionStatus {
            screen_recording: Access::NotAsked,
            ..PermissionStatus::ALL_ALLOWED
        };
        assert!(should_open_welcome(&status));
    }

    #[test]
    fn microphone_camera_or_input_monitoring_never_asked_does_not_reopen_it() {
        let status = PermissionStatus {
            input_monitoring: Access::NotAsked,
            microphone: Access::NotAsked,
            camera: Access::NotAsked,
            ..PermissionStatus::ALL_ALLOWED
        };
        assert!(!should_open_welcome(&status));
    }

    #[test]
    fn a_declined_microphone_camera_or_input_monitoring_does_not_reopen_it() {
        let status = PermissionStatus {
            input_monitoring: Access::Off,
            microphone: Access::Off,
            camera: Access::Off,
            ..PermissionStatus::ALL_ALLOWED
        };
        assert!(!should_open_welcome(&status));
    }

    #[test]
    fn welcome_reopens_to_finish_setup_after_the_restart() {
        let status = PermissionStatus {
            resume: true,
            ..PermissionStatus::ALL_ALLOWED
        };
        assert!(should_open_welcome(&status));
    }

    #[test]
    fn status_is_sent_in_the_frontends_spelling() {
        let json = serde_json::to_value(NOTHING_ASKED).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "screenRecording": "notAsked",
                "inputMonitoring": "notAsked",
                "microphone": "notAsked",
                "camera": "notAsked",
                "resume": false,
                "askedThisLaunch": false,
            })
        );
    }
}
