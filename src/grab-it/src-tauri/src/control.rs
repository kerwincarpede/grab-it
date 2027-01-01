use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
};

use interprocess::local_socket::{GenericFilePath, ListenerOptions, Name, Stream, prelude::*};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Manager;

use crate::rt::AppHandle;
use crate::{
    commands::{SettingsState, lock},
    settings::RecordingFormat,
};

pub const IDENTIFIER: &str = "com.kerwincarpede.grabit";
#[cfg(unix)]
const SOCKET_FILE: &str = "control.sock";
const MAX_REQUEST: u64 = 64 * 1024;

pub const ACCESS_OFF: &str = "Agent access is off. Turn on \"Let AI agents use Grab-it\" in Grab-it's Settings › AI integration, then try again.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "camelCase")]
pub enum Request {
    Displays,
    Windows,
    Shot(ShotRequest),
    Record(RecordRequest),
    Stop,
    Gif(GifRequest),
    Frames(FramesRequest),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordRequest {
    pub target: ShotTarget,
    pub format: RecordingFormat,
    pub fps: u32,
    #[serde(default)]
    pub cursor: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GifRequest {
    pub video: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    pub fps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FramesRequest {
    pub video: PathBuf,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotRequest {
    pub target: ShotTarget,
    #[serde(default)]
    pub delay_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ShotTarget {
    Screen,
    Display {
        display: String,
    },
    Window {
        window: String,
    },
    Region {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Reply {
    pub fn success(result: Value) -> Self {
        Self {
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(message.into()),
        }
    }

    pub fn into_result(self) -> Result<Value, String> {
        if self.ok {
            Ok(self.result.unwrap_or(Value::Null))
        } else {
            Err(self
                .error
                .unwrap_or_else(|| "Grab-it could not do that".into()))
        }
    }
}

pub fn allowed(app: &AppHandle) -> bool {
    lock(&app.state::<SettingsState>()).get().agent_access
}

pub fn respond(
    line: &str,
    allowed: impl Fn() -> bool,
    run: impl FnOnce(Request) -> Result<Value, String>,
) -> Reply {
    if !allowed() {
        return Reply::failure(ACCESS_OFF);
    }
    let request = match serde_json::from_str::<Request>(line.trim()) {
        Ok(request) => request,
        Err(err) => {
            return Reply::failure(format!(
                "Grab-it did not understand the request ({err}); is the command line the same version as the app?"
            ));
        }
    };
    match run(request) {
        _ if !allowed() => Reply::failure(ACCESS_OFF),
        Ok(result) => Reply::success(result),
        Err(message) => Reply::failure(message),
    }
}

#[cfg_attr(windows, allow(dead_code))]
pub fn data_dir() -> Option<PathBuf> {
    data_dir_from(|name| std::env::var_os(name).map(PathBuf::from))
}

pub fn data_dir_from(env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        env("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library").join("Application Support")
    } else {
        match env("XDG_DATA_HOME").filter(|dir| dir.is_absolute()) {
            Some(dir) => dir,
            None => env("HOME")?.join(".local").join("share"),
        }
    };
    if !base.is_absolute() {
        return None;
    }
    Some(base.join(IDENTIFIER))
}

pub fn executable() -> io::Result<PathBuf> {
    let current = std::env::current_exe()?;
    #[cfg(target_os = "linux")]
    let current = executable_from(std::env::var_os("APPIMAGE").map(PathBuf::from), current);
    Ok(current)
}

#[cfg(target_os = "linux")]
pub fn executable_from(appimage: Option<PathBuf>, current: PathBuf) -> PathBuf {
    match appimage {
        Some(appimage) if appimage.is_absolute() => appimage,
        _ => current,
    }
}

#[cfg(unix)]
pub fn socket_path() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join(SOCKET_FILE))
}

#[cfg(windows)]
pub fn socket_path() -> Option<PathBuf> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    Some(PathBuf::from(pipe_name(&user)))
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pipe_name(user: &str) -> String {
    let user: String = user
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    format!(r"\\.\pipe\{IDENTIFIER}.control.{user}")
}

fn name(path: &Path) -> io::Result<Name<'_>> {
    path.to_fs_name::<GenericFilePath>()
}

pub fn connect() -> io::Result<Stream> {
    let path =
        socket_path().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no data folder"))?;
    Stream::connect(name(&path)?)
}

pub fn send(stream: Stream, request: &Request) -> io::Result<Reply> {
    let mut line = serde_json::to_string(request).map_err(io::Error::other)?;
    line.push('\n');
    let mut reader = BufReader::new(stream);
    reader.get_mut().write_all(line.as_bytes())?;
    reader.get_mut().flush()?;
    let mut answer = String::new();
    reader.read_line(&mut answer)?;
    if answer.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Grab-it closed the connection without answering",
        ));
    }
    serde_json::from_str(answer.trim()).map_err(io::Error::other)
}

pub fn start(app: &AppHandle) {
    let listener = match listen() {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("Grab-it: the grab-it command line will not work: {err}");
            return;
        }
    };
    let app = app.clone();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            match connection {
                Ok(stream) => {
                    let app = app.clone();
                    std::thread::spawn(move || serve(&app, stream));
                }
                Err(err) => eprintln!("Grab-it: a command-line connection failed: {err}"),
            }
        }
    });
}

#[cfg(unix)]
fn listen() -> io::Result<interprocess::local_socket::Listener> {
    use interprocess::os::unix::local_socket::ListenerOptionsExt;
    use std::os::unix::fs::PermissionsExt;

    let path =
        socket_path().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no data folder"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let options = || {
        ListenerOptions::new()
            .name(name(&path).expect("a file path is a valid socket name"))
            .try_overwrite(true)
    };
    let listener = match options().mode(0o600).create_sync() {
        Err(err) if err.kind() == io::ErrorKind::Unsupported => options().create_sync()?,
        other => other?,
    };
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

#[cfg(windows)]
fn listen() -> io::Result<interprocess::local_socket::Listener> {
    use interprocess::os::windows::{
        local_socket::ListenerOptionsExt, security_descriptor::SecurityDescriptor,
    };

    let path =
        socket_path().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no user name"))?;
    let sddl = widestring::U16CString::from_str("D:P(A;;GA;;;OW)").map_err(io::Error::other)?;
    let security = SecurityDescriptor::deserialize(&sddl)?;
    ListenerOptions::new()
        .name(name(&path)?)
        .security_descriptor(security)
        .create_sync()
}

fn serve(app: &AppHandle, stream: Stream) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if let Err(err) = (&mut reader).take(MAX_REQUEST).read_line(&mut line) {
        eprintln!("Grab-it: could not read a command-line request: {err}");
        return;
    }
    let reply = respond(
        &line,
        || allowed(app),
        |request| crate::agent::run(app, request),
    );
    let mut answer = serde_json::to_string(&reply).unwrap_or_else(|err| {
        format!(r#"{{"ok":false,"error":"could not write the reply: {err}"}}"#)
    });
    answer.push('\n');
    let stream = reader.get_mut();
    if let Err(err) = stream
        .write_all(answer.as_bytes())
        .and_then(|()| stream.flush())
    {
        eprintln!("Grab-it: could not answer a command-line request: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requests_are_refused_while_access_is_off() {
        let mut ran = false;
        let reply = respond(
            r#"{"command":"displays"}"#,
            || false,
            |_| {
                ran = true;
                Ok(json!({}))
            },
        );
        assert!(!ran);
        assert_eq!(reply, Reply::failure(ACCESS_OFF));
        assert!(ACCESS_OFF.contains("Settings › AI integration"));
        assert_eq!(
            serde_json::to_value(&reply).unwrap(),
            json!({"ok": false, "error": ACCESS_OFF})
        );
    }

    #[test]
    fn nothing_is_handed_over_once_access_goes_off_while_a_request_runs() {
        let access = std::cell::Cell::new(true);
        let reply = respond(
            r#"{"command":"shot","target":{"kind":"screen"}}"#,
            || access.get(),
            |_| {
                access.set(false);
                Ok(json!({"path": "/shot.png"}))
            },
        );
        assert_eq!(reply, Reply::failure(ACCESS_OFF));
    }

    #[test]
    fn a_request_runs_while_access_is_on() {
        let reply = respond(
            "{\"command\":\"windows\"}\n",
            || true,
            |request| {
                assert_eq!(request, Request::Windows);
                Ok(json!({"windows": []}))
            },
        );
        assert_eq!(
            serde_json::to_value(&reply).unwrap(),
            json!({"ok": true, "result": {"windows": []}})
        );
    }

    #[test]
    fn a_failed_request_replies_with_its_message() {
        let reply = respond(
            r#"{"command":"displays"}"#,
            || true,
            |_| Err("no monitors".into()),
        );
        assert_eq!(reply.clone().into_result(), Err("no monitors".into()));
        assert_eq!(
            serde_json::to_value(&reply).unwrap(),
            json!({"ok": false, "error": "no monitors"})
        );
    }

    #[test]
    fn an_unknown_request_is_an_error() {
        let reply = respond(r#"{"command":"annotate"}"#, || true, |_| Ok(json!({})));
        assert!(!reply.ok);
        assert!(reply.error.unwrap().contains("did not understand"));
        assert!(!respond("not json", || true, |_| Ok(json!({}))).ok);
    }

    #[test]
    fn shot_requests_round_trip() {
        let request = Request::Shot(ShotRequest {
            target: ShotTarget::Region {
                x: -10,
                y: 20,
                width: 300,
                height: 200,
            },
            delay_ms: 1500,
            max_width: Some(800),
        });
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({
                "command": "shot",
                "target": {"kind": "region", "x": -10, "y": 20, "width": 300, "height": 200},
                "delayMs": 1500,
                "maxWidth": 800,
            })
        );
        assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
        assert_eq!(
            serde_json::from_str::<Request>(
                r#"{"command":"shot","target":{"kind":"window","window":"Firefox"}}"#
            )
            .unwrap(),
            Request::Shot(ShotRequest {
                target: ShotTarget::Window {
                    window: "Firefox".into()
                },
                delay_ms: 0,
                max_width: None,
            })
        );
    }

    #[test]
    fn recording_and_video_requests_round_trip() {
        let requests = [
            (
                Request::Record(RecordRequest {
                    target: ShotTarget::Window {
                        window: "Firefox".into(),
                    },
                    format: RecordingFormat::Mp4,
                    fps: 60,
                    cursor: true,
                    for_ms: Some(5000),
                }),
                json!({
                    "command": "record",
                    "target": {"kind": "window", "window": "Firefox"},
                    "format": "mp4",
                    "fps": 60,
                    "cursor": true,
                    "forMs": 5000,
                }),
            ),
            (Request::Stop, json!({"command": "stop"})),
            (
                Request::Gif(GifRequest {
                    video: PathBuf::from("/v/a.mp4"),
                    start_ms: Some(1000),
                    end_ms: None,
                    fps: 10,
                    width: Some(640),
                }),
                json!({"command": "gif", "video": "/v/a.mp4", "startMs": 1000, "fps": 10, "width": 640}),
            ),
            (
                Request::Frames(FramesRequest {
                    video: PathBuf::from("/v/a.mp4"),
                    count: 9,
                }),
                json!({"command": "frames", "video": "/v/a.mp4", "count": 9}),
            ),
        ];
        for (request, expected) in requests {
            let text = serde_json::to_string(&request).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), expected);
            assert_eq!(serde_json::from_str::<Request>(&text).unwrap(), request);
        }
    }

    #[test]
    fn the_data_folder_matches_tauris() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| PathBuf::from(value))
            }
        };
        if cfg!(target_os = "windows") {
            assert_eq!(
                data_dir_from(env(&[("APPDATA", r"C:\Users\me\AppData\Roaming")])),
                Some(PathBuf::from(r"C:\Users\me\AppData\Roaming").join(IDENTIFIER))
            );
        } else if cfg!(target_os = "macos") {
            assert_eq!(
                data_dir_from(env(&[("HOME", "/Users/me")])),
                Some(PathBuf::from(
                    "/Users/me/Library/Application Support/com.kerwincarpede.grabit"
                ))
            );
        } else {
            assert_eq!(
                data_dir_from(env(&[("HOME", "/home/me")])),
                Some(PathBuf::from(
                    "/home/me/.local/share/com.kerwincarpede.grabit"
                ))
            );
            assert_eq!(
                data_dir_from(env(&[("HOME", "/home/me"), ("XDG_DATA_HOME", "/data")])),
                Some(PathBuf::from("/data/com.kerwincarpede.grabit"))
            );
            assert_eq!(
                data_dir_from(env(&[("HOME", "/home/me"), ("XDG_DATA_HOME", "data")])),
                Some(PathBuf::from(
                    "/home/me/.local/share/com.kerwincarpede.grabit"
                ))
            );
            assert_eq!(data_dir_from(env(&[])), None);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn an_appimage_runs_as_the_appimage() {
        let mounted = PathBuf::from("/tmp/.mount_GrabXy/usr/bin/grab-it");
        assert_eq!(
            executable_from(
                Some(PathBuf::from("/home/me/Apps/Grab-it.AppImage")),
                mounted.clone()
            ),
            PathBuf::from("/home/me/Apps/Grab-it.AppImage")
        );
        assert_eq!(executable_from(None, mounted.clone()), mounted);
        assert_eq!(
            executable_from(Some(PathBuf::from("Grab-it.AppImage")), mounted.clone()),
            mounted
        );
    }

    #[test]
    fn pipe_names_keep_only_safe_characters() {
        assert_eq!(
            pipe_name("Kim Lee\\x"),
            r"\\.\pipe\com.kerwincarpede.grabit.control.KimLeex"
        );
    }
}
