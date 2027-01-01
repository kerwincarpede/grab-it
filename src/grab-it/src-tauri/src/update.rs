use std::{
    cell::Cell,
    ffi::OsStr,
    fs, io,
    path::Path,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, Url};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::rt::AppHandle;
use crate::{
    commands::{SettingsState, lock as lock_settings},
    settings::UpdateChannel,
    windows,
};

pub const UPDATE_STATUS_EVENT: &str = "update-status";

const FIRST_CHECK_AFTER: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_CHANGE_CHARS: usize = 100;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
const STABLE_ENDPOINT: &str =
    "https://github.com/kerwincarpede/grab-it/releases/latest/download/latest.json";
const RELEASES_API: &str = "https://api.github.com/repos/kerwincarpede/grab-it/releases";
const RELEASE_PAGE_SIZE: usize = 10;
const SILENCE_TIMEOUT: Duration = Duration::from_secs(30);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);

const RESTORE_FILE: &str = "update-library-restore.json";
const VERSION_FILE: &str = "version";

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
}

fn edge_candidate(releases: &[GithubRelease]) -> Option<Version> {
    releases
        .iter()
        .filter(|release| {
            !release.draft
                && release
                    .assets
                    .iter()
                    .any(|asset| asset.name == "latest.json")
        })
        .filter_map(|release| release.tag_name.strip_prefix('v'))
        .filter_map(|tag| Version::parse(tag).ok())
        .filter(|version| version.pre.is_empty() && version.build.is_empty())
        .max()
}

fn edge_endpoint(releases_api: &str) -> Result<String, String> {
    let started = Instant::now();
    for page in 1.. {
        let remaining = DISCOVERY_TIMEOUT
            .checked_sub(started.elapsed())
            .ok_or("Timed out finding the newest Edge release")?;
        let agent = ureq::Agent::config_builder()
            .tls_config(crate::net::tls_config())
            .timeout_global(Some(remaining))
            .build()
            .new_agent();
        let text = agent
            .get(format!(
                "{releases_api}?per_page={RELEASE_PAGE_SIZE}&page={page}"
            ))
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "Grab-it updater")
            .call()
            .map_err(|err| format!("Could not find Edge releases: {err}"))?
            .into_body()
            .read_to_string()
            .map_err(|err| err.to_string())?;
        let releases: Vec<GithubRelease> =
            serde_json::from_str(&text).map_err(|err| err.to_string())?;
        if let Some(version) = edge_candidate(&releases) {
            return Ok(format!(
                "https://github.com/kerwincarpede/grab-it/releases/download/v{version}/latest.json"
            ));
        }
        if releases.len() < RELEASE_PAGE_SIZE {
            break;
        }
    }
    Err("There is no published Edge update yet".into())
}

#[derive(Default)]
pub struct UpdateState {
    busy: AtomicBool,
    installing: AtomicBool,
    asked: AtomicBool,
    declined: Mutex<Option<String>>,
    status: Mutex<Option<UpdateStatus>>,
    pending: Mutex<Option<Update>>,
    switches: AtomicU64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trigger {
    Automatic,
    User,
    ChannelSwitch,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    version: String,
    #[serde(default)]
    items: Vec<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    current: String,
    version: String,
    date: Option<String>,
    changes: Vec<Changes>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, specta::Type)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UpdateStatus {
    Idle {
        current: String,
    },
    Checking {
        current: String,
    },
    UpToDate {
        current: String,
        checked_at: u64,
    },
    Available {
        info: UpdateInfo,
        declined: bool,
    },
    Installing {
        info: UpdateInfo,
        downloaded: u64,
        total: Option<u64>,
    },
    Failed {
        current: String,
        message: String,
        info: Option<UpdateInfo>,
    },
}

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEvent {
    status: UpdateStatus,
    show: bool,
}

pub fn start(app: &AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK_AFTER);
        loop {
            check(&app, Trigger::Automatic);
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

pub fn user_check(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(err) = windows::show_updates(&app) {
            eprintln!("Grab-it: could not open the Grab-it window: {err}");
        }
        check(&app, Trigger::User);
    });
}

fn endpoint(channel: UpdateChannel) -> Result<String, String> {
    match channel {
        UpdateChannel::Stable => Ok(STABLE_ENDPOINT.into()),
        UpdateChannel::Edge => edge_endpoint(RELEASES_API),
    }
}

pub fn installing(app: &AppHandle) -> bool {
    app.state::<UpdateState>().installing.load(Ordering::SeqCst)
}

pub fn channel_switched(app: &AppHandle) {
    let state = app.state::<UpdateState>();
    if state.installing.load(Ordering::SeqCst) {
        return;
    }
    *lock(&state.declined) = None;
    {
        let mut pending = lock(&state.pending);
        state.switches.fetch_add(1, Ordering::SeqCst);
        *pending = None;
        set_status(
            app,
            UpdateStatus::Checking {
                current: app.package_info().version.to_string(),
            },
            false,
        );
    }
    let app = app.clone();
    std::thread::spawn(move || check(&app, Trigger::ChannelSwitch));
}

fn chosen_channel(app: &AppHandle) -> UpdateChannel {
    app.try_state::<SettingsState>()
        .map(|state| lock_settings(&state).get().update_channel)
        .unwrap_or_default()
}

async fn find_update(app: &AppHandle, channel: UpdateChannel) -> Result<Option<Update>, String> {
    find_update_at(app, &endpoint(channel)?, SILENCE_TIMEOUT).await
}

async fn find_update_at(
    app: &AppHandle,
    endpoint: &str,
    silence: Duration,
) -> Result<Option<Update>, String> {
    let url = Url::parse(endpoint).map_err(|err| err.to_string())?;
    app.updater_builder()
        .configure_client(move |client| client.connect_timeout(silence).read_timeout(silence))
        .endpoints(vec![url])
        .map_err(|err| err.to_string())?
        .build()
        .map_err(|err| err.to_string())?
        .check()
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn update_status(app: AppHandle) -> UpdateStatus {
    current_status(&app)
}

#[tauri::command]
#[specta::specta]
pub fn update_check(app: AppHandle) {
    user_check(&app);
}

#[tauri::command]
#[specta::specta]
pub fn update_install(app: AppHandle) -> Result<(), String> {
    let state = app.state::<UpdateState>();
    let Some(update) = lock(&state.pending).clone() else {
        return Err("There is no update to install.".into());
    };
    let data_dir = app.path().app_data_dir().map_err(|err| err.to_string())?;
    if state.installing.swap(true, Ordering::SeqCst) {
        emit(&app, current_status(&app), true);
        return Ok(());
    }
    let library_open = app.get_webview_window(windows::MAIN_LABEL).is_some();
    std::thread::spawn(move || install_and_restart(&app, &update, &data_dir, library_open));
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn update_later(app: AppHandle) {
    let state = app.state::<UpdateState>();
    if state.installing.load(Ordering::SeqCst) {
        return;
    }
    let Some(update) = lock(&state.pending).clone() else {
        return;
    };
    *lock(&state.declined) = Some(update.version.clone());
    set_status(
        &app,
        UpdateStatus::Available {
            info: info_of(&update),
            declined: true,
        },
        false,
    );
}

fn check(app: &AppHandle, trigger: Trigger) {
    check_with(app, trigger, |channel| {
        tauri::async_runtime::block_on(find_update(app, channel))
    });
}

fn check_with(
    app: &AppHandle,
    trigger: Trigger,
    find: impl Fn(UpdateChannel) -> Result<Option<Update>, String>,
) {
    let state = app.state::<UpdateState>();
    if trigger == Trigger::User {
        state.asked.store(true, Ordering::SeqCst);
    }
    let ran = run_while_busy(
        &state.busy,
        &state.installing,
        &state.switches,
        &state.asked,
        |first| {
            let trigger = if first {
                trigger
            } else {
                Trigger::ChannelSwitch
            };
            check_once(app, trigger, &find)
        },
    );
    if !ran && trigger == Trigger::User {
        join_running(app);
    }
}

fn join_running(app: &AppHandle) {
    let state = app.state::<UpdateState>();
    if state.installing.load(Ordering::SeqCst) {
        state.asked.store(false, Ordering::SeqCst);
        emit(app, current_status(app), true);
        return;
    }
    let _pending = lock(&state.pending);
    if state.asked.load(Ordering::SeqCst) {
        set_status(
            app,
            UpdateStatus::Checking {
                current: app.package_info().version.to_string(),
            },
            true,
        );
    }
}

fn run_while_busy(
    busy: &AtomicBool,
    installing: &AtomicBool,
    switches: &AtomicU64,
    asked: &AtomicBool,
    mut attempt: impl FnMut(bool) -> u64,
) -> bool {
    if installing.load(Ordering::SeqCst) || busy.swap(true, Ordering::SeqCst) {
        return false;
    }
    let mut first = true;
    loop {
        let recorded_at = attempt(first);
        busy.store(false, Ordering::SeqCst);
        let settled =
            switches.load(Ordering::SeqCst) == recorded_at && !asked.load(Ordering::SeqCst);
        if settled || installing.load(Ordering::SeqCst) || busy.swap(true, Ordering::SeqCst) {
            return true;
        }
        first = false;
    }
}

fn check_once(
    app: &AppHandle,
    trigger: Trigger,
    find: impl Fn(UpdateChannel) -> Result<Option<Update>, String>,
) -> u64 {
    let state = app.state::<UpdateState>();
    let show = state.asked.load(Ordering::SeqCst);
    let mut report_failure = trigger != Trigger::Automatic;
    let current = app.package_info().version.to_string();
    let mut previous = current_status(app);
    if show || !matches!(previous, UpdateStatus::Available { .. }) {
        set_status(
            app,
            UpdateStatus::Checking {
                current: current.clone(),
            },
            show,
        );
    }
    loop {
        let seen = state.switches.load(Ordering::SeqCst);
        let channel = chosen_channel(app);
        let found = find(channel);
        if state.installing.load(Ordering::SeqCst) {
            state.asked.store(false, Ordering::SeqCst);
            return seen;
        }
        let mut pending = lock(&state.pending);
        if state.switches.load(Ordering::SeqCst) != seen {
            drop(pending);
            report_failure = true;
            previous = UpdateStatus::Idle {
                current: current.clone(),
            };
            continue;
        }
        let show = state.asked.swap(false, Ordering::SeqCst);
        match found {
            Ok(Some(update)) => {
                let declined = lock(&state.declined).clone();
                let status = UpdateStatus::Available {
                    info: info_of(&update),
                    declined: declined.as_deref() == Some(update.version.as_str()),
                };
                *pending = Some(update);
                set_status(app, status, show);
            }
            Ok(None) => {
                *pending = None;
                set_status(
                    app,
                    UpdateStatus::UpToDate {
                        current,
                        checked_at: now_ms(),
                    },
                    show,
                );
            }
            Err(err) => {
                eprintln!("Grab-it: could not check for updates: {err}");
                if report_failure || show {
                    set_status(
                        app,
                        UpdateStatus::Failed {
                            current,
                            message: err,
                            info: None,
                        },
                        show,
                    );
                } else {
                    let restored = match previous {
                        UpdateStatus::Checking { current } => UpdateStatus::Idle { current },
                        other => other,
                    };
                    set_status(app, restored, false);
                }
            }
        }
        return seen;
    }
}

fn clear_restore(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn note_appimage_version(data_dir: &Path, current: &Version, appimage: Option<&OsStr>) {
    if appimage.is_none() {
        return;
    }
    let noted = fs::create_dir_all(data_dir)
        .and_then(|()| fs::write(data_dir.join(VERSION_FILE), format!("{current}\n")));
    if let Err(err) = noted {
        eprintln!("Grab-it: could not note which version this is: {err}");
    }
}

pub fn take_library_restore(data_dir: &Path, current: &Version) -> bool {
    let path = data_dir.join(RESTORE_FILE);
    let contents = match fs::read(&path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return false,
        result => result,
    };
    if let Err(err) = clear_restore(&path) {
        eprintln!("Grab-it: could not consume the Library restore record: {err}");
        return false;
    }
    contents
        .ok()
        .and_then(|data| serde_json::from_slice::<String>(&data).ok())
        .is_some_and(|target| target == current.to_string())
}

fn install_with_restore<E>(
    data_dir: &Path,
    version: &str,
    library_open: bool,
    install: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    let path = data_dir.join(RESTORE_FILE);
    let saved = if library_open {
        fs::write(&path, serde_json::Value::from(version).to_string())
    } else {
        clear_restore(&path)
    };
    if let Err(err) = saved {
        eprintln!("Grab-it: could not prepare the Library for restart: {err}");
    }
    let result = install();
    if result.is_err()
        && let Err(err) = clear_restore(&path)
    {
        eprintln!("Grab-it: could not clear the Library restore record: {err}");
    }
    result
}

fn install_and_restart(app: &AppHandle, update: &Update, data_dir: &Path, library_open: bool) {
    let info = info_of(update);
    let installing = |downloaded: u64, total: Option<u64>| UpdateStatus::Installing {
        info: info.clone(),
        downloaded,
        total,
    };
    set_status(app, installing(0, None), true);
    let _ = crate::record::stop_and_wait(app);
    crate::steps::stop(app, crate::steps::Trigger::Keys);

    let downloaded = Cell::new(0u64);
    let total = Cell::new(None::<u64>);
    let mut sent_at: Option<Instant> = None;
    let installed = tauri::async_runtime::block_on(update.download(
        |chunk, length| {
            downloaded.set(downloaded.get() + chunk as u64);
            total.set(length);
            let done = length.is_some_and(|length| downloaded.get() >= length);
            if done || sent_at.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY) {
                sent_at = Some(Instant::now());
                report_progress(app, installing(downloaded.get(), length));
            }
        },
        || report_progress(app, installing(downloaded.get(), total.get())),
    ))
    .map_err(|err| err.to_string())
    .and_then(|bytes| {
        crate::record::finish_before_update(app)?;
        crate::closing::finish_windows(app, crate::steps::Trigger::Keys)
            .map_err(|_| crate::closing::NOT_SAVED)?;
        install_with_restore(data_dir, &update.version, library_open, || {
            update.install(bytes)
        })
        .map_err(|err| err.to_string())
    });
    match installed {
        Ok(()) => {
            crate::closing::save_windows(app);
            app.restart()
        }
        Err(err) => {
            eprintln!("Grab-it: could not install the update: {err}");
            crate::record::stay_open(app);
            let state = app.state::<UpdateState>();
            state.installing.store(false, Ordering::SeqCst);
            set_status(
                app,
                UpdateStatus::Failed {
                    current: update.current_version.clone(),
                    message: err,
                    info: Some(info),
                },
                true,
            );
        }
    }
}

fn current_status(app: &AppHandle) -> UpdateStatus {
    lock(&app.state::<UpdateState>().status)
        .clone()
        .unwrap_or_else(|| UpdateStatus::Idle {
            current: app.package_info().version.to_string(),
        })
}

fn set_status(app: &AppHandle, status: UpdateStatus, show: bool) {
    *lock(&app.state::<UpdateState>().status) = Some(status.clone());
    emit(app, status, show);
}

fn report_progress(app: &AppHandle, status: UpdateStatus) {
    set_status(app, status, false);
}

fn emit(app: &AppHandle, status: UpdateStatus, show: bool) {
    if let Err(err) = app.emit(UPDATE_STATUS_EVENT, UpdateEvent { status, show }) {
        eprintln!("Grab-it: could not report the update status: {err}");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or_default()
}

fn info_of(update: &Update) -> UpdateInfo {
    UpdateInfo {
        current: update.current_version.clone(),
        version: update.version.clone(),
        date: update
            .date
            .and_then(|_| update.raw_json.get("pub_date")?.as_str())
            .map(str::to_string),
        changes: changes_since(update)
            .into_iter()
            .map(|changes| Changes {
                items: changes.items.iter().map(|item| shorten(item)).collect(),
                ..changes
            })
            .collect(),
    }
}

fn changes_since(update: &Update) -> Vec<Changes> {
    let listed = update
        .raw_json
        .get("changes")
        .cloned()
        .and_then(|changes| serde_json::from_value(changes).ok())
        .unwrap_or_default();
    pick_changes(
        listed,
        &update.current_version,
        &update.version,
        update.body.as_deref(),
    )
}

fn pick_changes(
    listed: Vec<Changes>,
    current: &str,
    available: &str,
    notes: Option<&str>,
) -> Vec<Changes> {
    let (Ok(current), Ok(newest)) = (Version::parse(current), Version::parse(available)) else {
        return Vec::new();
    };
    let mut picked: Vec<(Version, Changes)> = listed
        .into_iter()
        .filter_map(|changes| {
            let version = Version::parse(&changes.version).ok()?;
            (version > current && version <= newest).then_some((version, changes))
        })
        .collect();
    picked.sort_by(|a, b| b.0.cmp(&a.0));
    if picked.is_empty()
        && let Some(notes) = notes
    {
        let items: Vec<String> = notes
            .lines()
            .filter_map(|line| line.trim().strip_prefix("- "))
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty())
            .collect();
        if !items.is_empty() {
            return vec![Changes {
                version: available.to_string(),
                items,
            }];
        }
    }
    picked.into_iter().map(|(_, changes)| changes).collect()
}

fn shorten(item: &str) -> String {
    if item.chars().count() <= MAX_CHANGE_CHARS {
        return item.to_string();
    }
    let cut: String = item.chars().take(MAX_CHANGE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tauri::Listener;

    #[test]
    fn an_open_library_is_recorded_before_install_and_restored_once() {
        let dir = tempfile::tempdir().unwrap();
        let version = Version::new(1, 2, 3);
        let record = dir.path().join(RESTORE_FILE);
        install_with_restore(dir.path(), "1.2.3", true, || {
            assert!(record.exists());
            Ok::<_, ()>(())
        })
        .unwrap();
        assert!(take_library_restore(dir.path(), &version));
        assert!(!take_library_restore(dir.path(), &version));
    }

    #[test]
    fn only_an_appimage_notes_its_version_for_the_installer() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let note = data.join("version");
        note_appimage_version(&data, &Version::new(1, 2, 3), None);
        assert!(!note.exists());
        let appimage = Some(OsStr::new("/home/me/.local/bin/Grab-it.AppImage"));
        for version in [Version::new(1, 3, 0), Version::new(1, 2, 4)] {
            note_appimage_version(&data, &version, appimage);
            assert_eq!(fs::read_to_string(&note).unwrap(), format!("{version}\n"));
        }
    }

    #[test]
    fn a_closed_library_leaves_no_restore_record() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join(RESTORE_FILE);
        fs::write(&record, r#""1.2.3""#).unwrap();
        install_with_restore(dir.path(), "1.2.3", false, || {
            assert!(!record.exists());
            Ok::<_, ()>(())
        })
        .unwrap();
        assert!(!take_library_restore(dir.path(), &Version::new(1, 2, 3)));
    }

    #[test]
    fn a_failed_install_clears_the_handoff() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            install_with_restore(dir.path(), "1.2.3", true, || Err("installer failed")),
            Err("installer failed")
        );
        assert!(!dir.path().join(RESTORE_FILE).exists());
    }

    #[test]
    fn an_ordinary_launch_discards_invalid_records_and_other_versions() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join(RESTORE_FILE);
        let version = Version::new(1, 2, 3);
        assert!(!take_library_restore(dir.path(), &version));
        for contents in [r#""1.2.4""#, r#""broken""#, "bad json"] {
            fs::write(&record, contents).unwrap();
            assert!(!take_library_restore(dir.path(), &version));
            assert!(!record.exists());
        }
    }

    fn changes(version: &str, items: &[&str]) -> Changes {
        Changes {
            version: version.into(),
            items: items.iter().map(|item| item.to_string()).collect(),
        }
    }

    #[test]
    fn stable_keeps_its_manifest_endpoint() {
        assert_eq!(
            endpoint(UpdateChannel::Stable).unwrap(),
            "https://github.com/kerwincarpede/grab-it/releases/latest/download/latest.json"
        );
        let url = Url::parse(&endpoint(UpdateChannel::Stable).unwrap()).unwrap();
        assert_eq!(url.scheme(), "https");
    }

    #[test]
    fn edge_uses_version_order_and_ignores_drafts_and_incomplete_releases() {
        let releases: Vec<GithubRelease> = serde_json::from_value(json!([
            {"tag_name":"v0.10.0", "draft":false, "assets":[{"name":"latest.json"}]},
            {"tag_name":"v0.9.0", "draft":false, "assets":[{"name":"latest.json"}]},
            {"tag_name":"v0.11.0", "draft":true, "assets":[{"name":"latest.json"}]},
            {"tag_name":"v0.12.0", "draft":false, "assets":[]},
            {"tag_name":"edge", "draft":false, "assets":[{"name":"latest.json"}]},
            {"tag_name":"v1.0.0-beta.1", "draft":false, "assets":[{"name":"latest.json"}]}
        ]))
        .unwrap();
        assert_eq!(edge_candidate(&releases), Some(Version::new(0, 10, 0)));
        assert_eq!(edge_candidate(&[]), None);
    }

    fn serve(
        answer: impl Fn(&str, &mut std::net::TcpStream) + Send + 'static,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (send, asked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let request = lines.next().unwrap().unwrap();
                let path = request.split(' ').nth(1).unwrap().to_owned();
                while lines.next().unwrap().unwrap() != "" {}
                let _ = send.send(path.clone());
                answer(&path, &mut stream);
            }
        });
        (address, asked)
    }

    fn reply(stream: &mut std::net::TcpStream, body: &str) {
        use std::io::Write;
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    #[test]
    fn edge_reads_only_as_many_releases_as_it_takes_to_find_one() {
        let listed = |range: std::ops::Range<usize>, manifest: bool| {
            let assets = if manifest {
                json!([{ "name": "latest.json" }])
            } else {
                json!([])
            };
            let releases: Vec<_> = range
                .map(|patch| {
                    json!({ "tag_name": format!("v0.1.{patch}"), "draft": false, "assets": assets })
                })
                .collect();
            serde_json::to_string(&releases).unwrap()
        };
        let (api, asked) = serve(move |path, stream| {
            let page = path.rsplit('=').next().unwrap();
            reply(
                stream,
                &match page {
                    "1" => listed(20..30, false),
                    "2" => listed(10..20, true),
                    _ => listed(0..10, true),
                },
            );
        });
        assert_eq!(
            edge_endpoint(&api).unwrap(),
            "https://github.com/kerwincarpede/grab-it/releases/download/v0.1.19/latest.json"
        );
        assert_eq!(asked.try_iter().count(), 2);
        let (empty, _asked) = serve(|_, stream| reply(stream, "[]"));
        assert!(edge_endpoint(&empty).is_err());
    }

    #[test]
    fn a_check_or_download_that_goes_silent_ends() {
        use std::io::Write;
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context.config_mut().version = Some("0.1.0".into());
        context.config_mut().plugins.0.insert(
            "updater".into(),
            json!({ "pubkey": "", "dangerousInsecureTransportProtocol": true }),
        );
        let app = tauri::test::mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .unwrap();
        let held = Mutex::new(Vec::new());
        let (server, _asked) = serve(move |path, stream| {
            if path == "/manifest" {
                let host = stream.local_addr().unwrap();
                let package = json!({ "signature": "", "url": format!("http://{host}/package") });
                let platforms: serde_json::Map<_, _> = ["darwin", "linux", "windows"]
                    .iter()
                    .flat_map(|os| ["x86_64", "aarch64"].map(|arch| format!("{os}-{arch}")))
                    .map(|target| (target, package.clone()))
                    .collect();
                let manifest = json!({ "version": "0.2.0", "platforms": platforms });
                reply(stream, &manifest.to_string());
                return;
            }
            if path == "/package" {
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nsome"
                );
            }
            lock(&held).push(stream.try_clone().unwrap());
        });
        let silence = Duration::from_millis(300);
        let started = Instant::now();
        tauri::async_runtime::block_on(async {
            let find = |path: &str| format!("{server}{path}");
            assert!(
                find_update_at(app.handle(), &find("/silent"), silence)
                    .await
                    .is_err()
            );
            let update = find_update_at(app.handle(), &find("/manifest"), silence)
                .await
                .unwrap()
                .unwrap();
            let mut received = 0;
            let downloaded = update.download(|chunk, _| received += chunk, || {}).await;
            assert!(downloaded.is_err());
            assert_eq!(received, 4);
        });
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn stable_is_the_endpoint_older_copies_use() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            config["plugins"]["updater"]["endpoints"][0],
            endpoint(UpdateChannel::Stable).unwrap()
        );
    }

    #[test]
    fn a_switch_while_busy_is_checked_before_busy_is_released() {
        let busy = AtomicBool::new(false);
        let installing = AtomicBool::new(false);
        let switches = AtomicU64::new(0);
        let asked = AtomicBool::new(false);
        let mut runs = Vec::new();
        let ran = run_while_busy(&busy, &installing, &switches, &asked, |first| {
            runs.push(first);
            let recorded_at = switches.load(Ordering::SeqCst);
            if first {
                switches.fetch_add(1, Ordering::SeqCst);
                assert!(!run_while_busy(
                    &busy,
                    &installing,
                    &switches,
                    &asked,
                    |_| { panic!("a busy check must not run a second one") }
                ));
            }
            recorded_at
        });
        assert!(ran);
        assert_eq!(runs, vec![true, false]);
        assert!(!busy.load(Ordering::SeqCst));
    }

    #[test]
    fn a_check_without_a_switch_runs_once() {
        let busy = AtomicBool::new(false);
        let installing = AtomicBool::new(false);
        let switches = AtomicU64::new(3);
        let asked = AtomicBool::new(false);
        let mut runs = 0;
        assert!(run_while_busy(
            &busy,
            &installing,
            &switches,
            &asked,
            |_| {
                runs += 1;
                3
            }
        ));
        assert_eq!(runs, 1);
        assert!(!busy.load(Ordering::SeqCst));
    }

    #[test]
    fn no_check_runs_while_an_update_installs() {
        let busy = AtomicBool::new(false);
        let installing = AtomicBool::new(true);
        let switches = AtomicU64::new(0);
        let asked = AtomicBool::new(false);
        assert!(!run_while_busy(
            &busy,
            &installing,
            &switches,
            &asked,
            |_| { panic!("no check while installing") }
        ));
        assert!(!busy.load(Ordering::SeqCst));
    }

    #[test]
    fn only_versions_since_this_one_count_newest_first() {
        let listed = vec![
            changes("0.3.0", &["Three"]),
            changes("0.5.0", &["Five"]),
            changes("0.10.0", &["Ten"]),
            changes("0.4.0", &["Four"]),
            changes("0.6.0", &["Six"]),
            changes("not a version", &["?"]),
        ];
        let picked = pick_changes(listed, "0.3.0", "0.5.0", None);
        assert_eq!(
            picked,
            vec![changes("0.5.0", &["Five"]), changes("0.4.0", &["Four"])]
        );
    }

    #[test]
    fn without_a_changelog_the_notes_stand_in() {
        let picked = pick_changes(Vec::new(), "0.3.0", "0.4.0", Some("- One\n- Two\n\nmore"));
        assert_eq!(picked, vec![changes("0.4.0", &["One", "Two"])]);
        assert!(pick_changes(Vec::new(), "0.3.0", "0.4.0", Some("prose")).is_empty());
        assert!(pick_changes(Vec::new(), "0.3.0", "0.4.0", None).is_empty());
    }

    #[test]
    fn long_changes_are_shortened() {
        let long = "x".repeat(150);
        let short = shorten(&long);
        assert_eq!(short.chars().count(), MAX_CHANGE_CHARS);
        assert!(short.ends_with('…'));
        assert_eq!(shorten("Short"), "Short");
    }

    fn info() -> UpdateInfo {
        UpdateInfo {
            current: "0.2.0".into(),
            version: "0.3.0".into(),
            date: Some("2026-11-01T12:00:00Z".into()),
            changes: vec![changes("0.3.0", &["One"])],
        }
    }

    fn info_json() -> serde_json::Value {
        json!({
            "current": "0.2.0",
            "version": "0.3.0",
            "date": "2026-11-01T12:00:00Z",
            "changes": [{ "version": "0.3.0", "items": ["One"] }],
        })
    }

    fn app() -> tauri::App<tauri::test::MockRuntime> {
        tauri::test::mock_builder()
            .manage(UpdateState::default())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap()
    }

    fn events(app: &AppHandle) -> std::sync::mpsc::Receiver<serde_json::Value> {
        let (send, events) = std::sync::mpsc::channel();
        app.listen_any(UPDATE_STATUS_EVENT, move |event| {
            let _ = send.send(serde_json::from_str(event.payload()).unwrap());
        });
        events
    }

    fn sent(events: &std::sync::mpsc::Receiver<serde_json::Value>) -> Vec<(String, bool)> {
        events
            .try_iter()
            .map(|event| {
                let state = event["status"]["state"].as_str().unwrap().to_owned();
                (state, event["show"].as_bool().unwrap())
            })
            .collect()
    }

    #[test]
    fn download_progress_does_not_open_the_updates_dialog() {
        let app = app();
        let events = events(app.handle());
        let status = UpdateStatus::Installing {
            info: info(),
            downloaded: 512,
            total: Some(1024),
        };
        report_progress(app.handle(), status.clone());
        assert_eq!(sent(&events), [("installing".to_owned(), false)]);
        assert_eq!(current_status(app.handle()), status);
    }

    fn offline(_: UpdateChannel) -> Result<Option<Update>, String> {
        Err("offline".into())
    }

    fn named(states: &[(&str, bool)]) -> Vec<(String, bool)> {
        states
            .iter()
            .map(|(state, show)| (state.to_string(), *show))
            .collect()
    }

    #[test]
    fn a_failed_background_check_stays_quiet() {
        let app = app();
        let events = events(app.handle());
        check_with(app.handle(), Trigger::Automatic, offline);
        assert_eq!(
            sent(&events),
            named(&[("checking", false), ("idle", false)])
        );
    }

    #[test]
    fn a_user_who_joins_a_background_check_hears_that_it_failed() {
        let app = app();
        let handle = app.handle();
        let events = events(handle);
        check_with(handle, Trigger::Automatic, |channel| {
            check_with(handle, Trigger::User, |_| {
                panic!("a busy check must not run a second one")
            });
            offline(channel)
        });
        assert_eq!(
            sent(&events),
            named(&[("checking", false), ("checking", true), ("failed", true)])
        );
        check_with(handle, Trigger::Automatic, offline);
        assert!(sent(&events).iter().all(|(_, show)| !show));
    }

    #[test]
    fn a_user_who_asks_as_a_check_ends_gets_one_of_their_own() {
        let busy = AtomicBool::new(false);
        let installing = AtomicBool::new(false);
        let switches = AtomicU64::new(0);
        let asked = AtomicBool::new(false);
        let mut runs = 0;
        run_while_busy(&busy, &installing, &switches, &asked, |first| {
            runs += 1;
            asked.store(first, Ordering::SeqCst);
            0
        });
        assert_eq!(runs, 2);
    }

    #[test]
    fn a_check_asked_for_during_an_install_shows_the_install() {
        let app = app();
        let state = app.state::<UpdateState>();
        state.installing.store(true, Ordering::SeqCst);
        let status = UpdateStatus::Installing {
            info: info(),
            downloaded: 0,
            total: None,
        };
        set_status(app.handle(), status, true);
        let events = events(app.handle());
        check_with(app.handle(), Trigger::User, |_| {
            panic!("no check while installing")
        });
        assert_eq!(sent(&events), named(&[("installing", true)]));
        assert!(!state.asked.load(Ordering::SeqCst));
    }

    #[test]
    fn the_status_serializes_as_the_frontend_expects() {
        let cases = [
            (
                UpdateStatus::Idle {
                    current: "0.2.0".into(),
                },
                json!({ "state": "idle", "current": "0.2.0" }),
            ),
            (
                UpdateStatus::Checking {
                    current: "0.2.0".into(),
                },
                json!({ "state": "checking", "current": "0.2.0" }),
            ),
            (
                UpdateStatus::UpToDate {
                    current: "0.2.0".into(),
                    checked_at: 1_700_000_000_000,
                },
                json!({ "state": "upToDate", "current": "0.2.0", "checkedAt": 1_700_000_000_000u64 }),
            ),
            (
                UpdateStatus::Available {
                    info: info(),
                    declined: false,
                },
                json!({ "state": "available", "info": info_json(), "declined": false }),
            ),
            (
                UpdateStatus::Installing {
                    info: info(),
                    downloaded: 512,
                    total: None,
                },
                json!({ "state": "installing", "info": info_json(), "downloaded": 512, "total": null }),
            ),
            (
                UpdateStatus::Failed {
                    current: "0.2.0".into(),
                    message: "offline".into(),
                    info: None,
                },
                json!({ "state": "failed", "current": "0.2.0", "message": "offline", "info": null }),
            ),
            (
                UpdateStatus::Failed {
                    current: "0.2.0".into(),
                    message: "bad signature".into(),
                    info: Some(UpdateInfo {
                        date: None,
                        ..info()
                    }),
                },
                json!({
                    "state": "failed",
                    "current": "0.2.0",
                    "message": "bad signature",
                    "info": { "current": "0.2.0", "version": "0.3.0", "date": null,
                              "changes": [{ "version": "0.3.0", "items": ["One"] }] },
                }),
            ),
        ];
        for (status, expected) in cases {
            assert_eq!(serde_json::to_value(&status).unwrap(), expected);
        }
        let event = UpdateEvent {
            status: UpdateStatus::Idle {
                current: "0.2.0".into(),
            },
            show: true,
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({ "status": { "state": "idle", "current": "0.2.0" }, "show": true })
        );
    }
}
