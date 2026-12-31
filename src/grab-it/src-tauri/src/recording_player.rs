use std::{path::PathBuf, time::Duration};

use serde::Serialize;
use tauri::State;

use crate::{
    ffmpeg::{self, FfmpegStatus},
    recording_editor::RecordingEditorState,
    rt::{AppHandle, WebviewWindow},
};

const FFMPEG_PATIENCE: Duration = Duration::from_secs(15);
const FFMPEG_POLL: Duration = Duration::from_millis(100);

#[tauri::command]
#[specta::specta]
pub fn recording_open_file(
    pick: u32,
    path: PathBuf,
    window: WebviewWindow,
    state: State<'_, RecordingEditorState>,
) -> Result<(), String> {
    let path = state.allowed(window.label(), &path)?;
    hand_over(&window, pick, path)
}

#[cfg(target_os = "linux")]
fn hand_over(window: &WebviewWindow, pick: u32, path: PathBuf) -> Result<(), String> {
    use std::{cell::Cell, rc::Rc};

    use gtk::glib::{ObjectExt, SignalHandlerId};
    use webkit2gtk::{FileChooserRequestExt, WebViewExt};

    let path = path
        .into_os_string()
        .into_string()
        .map_err(|_| "the recording's path is not text")?;
    window
        .with_webview(move |webview| {
            let view = webview.inner();
            let handler: Rc<Cell<Option<SignalHandlerId>>> = Rc::default();
            let connected = handler.clone();
            let wanted = format!("video/x-grab-it-{pick}");
            let id = view.connect_run_file_chooser(move |view, request| {
                if !request.mime_types().iter().any(|kind| *kind == wanted) {
                    return false;
                }
                request.select_files(&[&path]);
                if let Some(id) = connected.take() {
                    view.disconnect(id);
                }
                true
            });
            handler.set(Some(id));
        })
        .and_then(|()| {
            window.eval(format!(
                "document.getElementById('recording-file-{pick}')?.click()"
            ))
        })
        .map_err(|err| err.to_string())
}

#[cfg(not(target_os = "linux"))]
fn hand_over(_window: &WebviewWindow, _pick: u32, _path: PathBuf) -> Result<(), String> {
    Err("this system plays recordings without opening them first".to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordingProbe {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub install: Option<String>,
}

#[tauri::command]
#[specta::specta]
pub async fn recording_probe(
    file_name: String,
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, RecordingEditorState>,
) -> Result<RecordingProbe, String> {
    let path = state.source_for(window.label(), &file_name)?;
    tauri::async_runtime::spawn_blocking(move || {
        let ready = ready_soon(&app).ok_or("ffmpeg is not ready")?;
        let probe = ffmpeg::probe_file(&ready.path, &path);
        let (Some(duration_ms), Some((width, height))) = (probe.duration_ms, probe.size) else {
            return Err(format!("ffmpeg cannot read {file_name}"));
        };
        Ok(RecordingProbe {
            duration_ms,
            width,
            height,
            install: install_player().map(str::to_owned),
        })
    })
    .await
    .map_err(|err| format!("could not read the recording: {err}"))?
}

fn ready_soon(app: &AppHandle) -> Option<ffmpeg::Ready> {
    if let Some(ready) = ffmpeg::ready(app) {
        return Some(ready);
    }
    ffmpeg::prepare_in_background(app);
    let polls = FFMPEG_PATIENCE.as_millis() / FFMPEG_POLL.as_millis();
    for _ in 0..polls {
        std::thread::sleep(FFMPEG_POLL);
        if let Some(ready) = ffmpeg::ready(app) {
            return Some(ready);
        }
        if matches!(ffmpeg::status(app), FfmpegStatus::Failed { .. }) {
            return None;
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn install_player() -> Option<&'static str> {
    let release = std::fs::read_to_string("/etc/os-release").ok()?;
    player_packages(&release)
}

#[cfg(not(target_os = "linux"))]
fn install_player() -> Option<&'static str> {
    None
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn player_packages(os_release: &str) -> Option<&'static str> {
    let value = |key: &str| {
        os_release
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(name, _)| *name == key)
            .map_or("", |(_, value)| value.trim_matches(['"', '\'']))
    };
    let (own, like) = (value("ID"), value("ID_LIKE"));
    own.split_whitespace()
        .chain(like.split_whitespace())
        .find_map(|family| match family {
            "debian" | "ubuntu" => {
                Some("sudo apt install gstreamer1.0-libav gstreamer1.0-plugins-bad")
            }
            "fedora" => Some("sudo dnf install gstreamer1-plugin-libav gstreamer1-plugin-openh264"),
            "suse" | "opensuse" => {
                Some("sudo zypper install gstreamer-plugins-libav gstreamer-plugin-openh264")
            }
            "arch" => Some("sudo pacman -S gst-libav gst-plugins-bad"),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_is_named_for_the_systems_package_manager() {
        let command =
            |release: &str| player_packages(release).and_then(|text| text.split(' ').nth(1));
        assert_eq!(
            command("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n"),
            Some("apt")
        );
        assert_eq!(
            command("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n"),
            Some("apt")
        );
        assert_eq!(command("ID=fedora\nVERSION_ID=45\n"), Some("dnf"));
        assert_eq!(
            command("ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n"),
            Some("dnf")
        );
        assert_eq!(
            command("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"),
            Some("zypper")
        );
        assert_eq!(command("ID=endeavouros\nID_LIKE='arch'\n"), Some("pacman"));
        assert_eq!(command("ID=nixos\n"), None);
        assert_eq!(command(""), None);
    }
}
