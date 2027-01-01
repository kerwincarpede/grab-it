use std::time::Duration;

use serde::Serialize;
#[cfg(target_os = "linux")]
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{State, WebviewUrl};

#[cfg(target_os = "linux")]
use crate::windows::RECORDING_LABEL_PREFIX;
use crate::{
    ffmpeg::{self, FfmpegStatus},
    recording_editor::RecordingEditorState,
    rt::{AppHandle, WebviewWindow},
};

const FFMPEG_PATIENCE: Duration = Duration::from_secs(15);
const FFMPEG_POLL: Duration = Duration::from_millis(100);
#[cfg(target_os = "linux")]
pub const PAGE_SCHEME: &str = "grab-it-player";
#[cfg(target_os = "linux")]
const LOCAL_SCHEME: &str = if cfg!(dev) { "http" } else { PAGE_SCHEME };
#[cfg(target_os = "linux")]
const PAGE_ORIGIN: &str = "grab-it-player://localhost";

pub fn page_url() -> WebviewUrl {
    const PAGE: &str = "index.html#/recording";

    #[cfg(target_os = "linux")]
    if !cfg!(dev)
        && let Ok(url) = format!("{PAGE_ORIGIN}/{PAGE}").parse()
    {
        return WebviewUrl::CustomProtocol(url);
    }
    WebviewUrl::App(PAGE.into())
}

#[cfg(target_os = "linux")]
pub fn serve_page(app: &AppHandle, request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let Some(asset) = app.asset_resolver().get(request.uri().path().to_owned()) else {
        let mut missing = Response::default();
        *missing.status_mut() = StatusCode::NOT_FOUND;
        return missing;
    };
    Response::builder()
        .header(header::CONTENT_TYPE, asset.mime_type())
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, PAGE_ORIGIN)
        .body(asset.bytes().to_vec())
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
pub fn plays_files() -> tauri::plugin::TauriPlugin<crate::rt::Rt> {
    use webkit2gtk::{SecurityManagerExt, SettingsExt, WebContextExt, WebViewExt};

    tauri::plugin::Builder::new("recording-files")
        .on_webview_ready(|webview| {
            let plays = webview.label().starts_with(RECORDING_LABEL_PREFIX);
            if cfg!(dev) && !plays {
                return;
            }
            let done = webview.with_webview(move |webview| {
                let view = webview.inner();
                if plays && let Some(settings) = view.settings() {
                    settings.set_allow_file_access_from_file_urls(true);
                }
                if let Some(security) = view.context().and_then(|web| web.security_manager()) {
                    security.register_uri_scheme_as_local(LOCAL_SCHEME);
                }
            });
            if let Err(err) = done {
                eprintln!("Grab-it: recordings may not play in the video editor: {err}");
            }
        })
        .build()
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
