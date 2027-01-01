use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};

use crate::commands::{SettingsState, lock};
use crate::joins::Joined;
use crate::library::{
    LIBRARY_CHANGED_EVENT, Library, LibraryError, LibraryResult, LibraryState, SHOT_COLUMNS, Shot,
    ShotKind, UNCLEAR_MODE, current_save_folder, remove_if_present, remove_original,
    require_reachable, shot_from_row, trashed_files,
};
use crate::rt::AppHandle;
use crate::settings::{Removal, Retention};

pub const LIBRARY_CLEANED_EVENT: &str = "library-cleaned";
pub const CLEANUP_PROGRESS_EVENT: &str = "cleanup-progress";
pub const CLEANUP_DONE_EVENT: &str = "cleanup-done";

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct KindUsage {
    pub count: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub image: KindUsage,
    pub gif: KindUsage,
    pub video: KindUsage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiskSpace {
    pub free: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LibraryStorage {
    pub image: KindUsage,
    pub gif: KindUsage,
    pub video: KindUsage,
    pub disk: Option<DiskSpace>,
    pub due: Usage,
    pub unproven: u32,
    pub failed: u32,
}

pub fn usage(library: &Library) -> LibraryResult<Usage> {
    let mut stmt = library.connection().prepare(
        "SELECT kind, COUNT(*), coalesce(SUM(bytes), 0)
         FROM shots WHERE missing = 0 GROUP BY kind",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, u32>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut usage = Usage::default();
    for row in rows {
        let (kind, count, bytes) = row?;
        let slot = match ShotKind::from_column(&kind) {
            ShotKind::Image => &mut usage.image,
            ShotKind::Gif => &mut usage.gif,
            ShotKind::Video => &mut usage.video,
        };
        slot.count += count;
        slot.bytes += bytes.max(0) as u64;
    }
    Ok(usage)
}

pub fn disk_space(folder: &Path) -> Option<DiskSpace> {
    let existing = folder.ancestors().find(|path| path.is_dir())?;
    let stats = fs4::statvfs(existing).ok()?;
    (stats.total_space() > 0).then(|| DiskSpace {
        free: stats.available_space(),
        total: stats.total_space(),
    })
}

pub fn is_protected(shot: &Shot) -> bool {
    shot.keep || !shot.tags.is_empty() || !shot.notes.trim().is_empty() || has_edits(shot)
}

fn is_joined(shot: &Shot, joined: &mut Joined) -> bool {
    shot.kind == ShotKind::Video && joined.holds(&shot.path)
}

fn has_edits(shot: &Shot) -> bool {
    crate::capture::annotations_path(&shot.path).exists()
        || (shot.kind.is_recording() && crate::recording_editor::edits_path(&shot.path).exists())
}

fn cutoff(retention: &Retention, kind: ShotKind, now_ms: i64) -> Option<i64> {
    Some(match retention.days(kind)? {
        0 => i64::MAX,
        days => now_ms.saturating_sub(i64::from(days) * DAY_MS),
    })
}

fn is_old(shot: &Shot, retention: &Retention, now_ms: i64) -> bool {
    cutoff(retention, shot.kind, now_ms).is_some_and(|cutoff| shot.captured_at < cutoff)
}

fn is_proven(shot: &Shot) -> bool {
    shot.mode
        .as_deref()
        .is_some_and(|mode| mode != UNCLEAR_MODE)
}

pub fn due(library: &Library, retention: &Retention, now_ms: i64) -> LibraryResult<Vec<Shot>> {
    let mut shots = old_and_unprotected(library, retention, now_ms)?;
    shots.retain(is_proven);
    Ok(shots)
}

fn old_and_unprotected(
    library: &Library,
    retention: &Retention,
    now_ms: i64,
) -> LibraryResult<Vec<Shot>> {
    let mut stmt = library.connection().prepare(&format!(
        "SELECT {SHOT_COLUMNS} FROM shots s
         WHERE s.missing = 0 AND s.kind = ?1 AND s.captured_at < ?2 AND s.keep = 0
           AND trim(s.notes) = ''
           AND NOT EXISTS (SELECT 1 FROM shot_tags t WHERE t.shot_id = s.id)
         ORDER BY s.captured_at, s.id"
    ))?;
    let mut due = Vec::new();
    let mut joined = Joined::default();
    for kind in [ShotKind::Image, ShotKind::Gif, ShotKind::Video] {
        let Some(cutoff) = cutoff(retention, kind, now_ms) else {
            continue;
        };
        let shots = stmt
            .query_map(rusqlite::params![kind.as_str(), cutoff], shot_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        due.extend(
            shots
                .into_iter()
                .filter(|shot| !has_edits(shot) && !is_joined(shot, &mut joined)),
        );
    }
    Ok(due)
}

pub fn due_usage(
    library: &Library,
    retention: &Retention,
    now_ms: i64,
) -> LibraryResult<(Usage, u32)> {
    let mut usage = Usage::default();
    let mut unproven = 0;
    for shot in old_and_unprotected(library, retention, now_ms)? {
        if !is_proven(&shot) {
            unproven += 1;
            continue;
        }
        let slot = match shot.kind {
            ShotKind::Image => &mut usage.image,
            ShotKind::Gif => &mut usage.gif,
            ShotKind::Video => &mut usage.video,
        };
        slot.count += 1;
        slot.bytes += shot.bytes.unwrap_or(0);
    }
    Ok((usage, unproven))
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Cleaned {
    pub count: u32,
    pub bytes: u64,
    pub failed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u32,
    pub total: u32,
    pub bytes: u64,
}

pub type RemoveFiles<'a> = dyn Fn(&[PathBuf], Removal) -> io::Result<()> + Sync + 'a;

#[cfg(target_os = "macos")]
fn move_to_trash(path: &Path) -> Result<(), trash::Error> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut without_finder = trash::TrashContext::new();
    without_finder.set_delete_method(DeleteMethod::NsFileManager);
    if crate::library::is_link(path) {
        return without_finder.delete(path);
    }
    trash::delete(path).or_else(|err| {
        eprintln!("Grab-it: Finder did not move a file to the Trash: {err}");
        without_finder.delete(path)
    })
}

#[cfg(not(target_os = "macos"))]
use trash::delete as move_to_trash;

pub fn remove_files(files: &[PathBuf], removal: Removal) -> io::Result<()> {
    let Some((main, sidecars)) = files.split_first() else {
        return Ok(());
    };
    match removal {
        Removal::Trash => {
            if main.exists() {
                move_to_trash(main).map_err(io::Error::other)?;
            } else {
                require_reachable(main)?;
            }
            for sidecar in sidecars.iter().filter(|path| path.exists()) {
                if let Err(err) = move_to_trash(sidecar) {
                    eprintln!(
                        "Grab-it: could not move {} to the Trash: {err}",
                        sidecar.display()
                    );
                }
            }
        }
        Removal::Permanent => {
            remove_original(main)?;
            for sidecar in sidecars {
                let is_folder = sidecar.symlink_metadata().is_ok_and(|meta| meta.is_dir());
                let removed = if is_folder {
                    std::fs::remove_dir_all(sidecar)
                } else {
                    remove_if_present(sidecar)
                };
                if let Err(err) = removed {
                    eprintln!("Grab-it: could not delete {}: {err}", sidecar.display());
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct CleanupLock {
    run: Mutex<RunState>,
    last_failed: AtomicU32,
    notes_being_typed: Mutex<HashSet<i64>>,
}

#[derive(Debug, Default)]
struct RunState {
    running: bool,
    stop: bool,
}

impl CleanupLock {
    fn state(&self) -> MutexGuard<'_, RunState> {
        self.run.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn try_begin(&self) -> Option<CleanupGuard<'_>> {
        let mut state = self.state();
        if state.running {
            return None;
        }
        *state = RunState {
            running: true,
            stop: false,
        };
        Some(CleanupGuard(self))
    }

    pub fn request_stop(&self) -> bool {
        let mut state = self.state();
        state.stop = state.running;
        state.running
    }

    pub fn set_note_being_typed(&self, id: i64, typing: bool) {
        let mut notes = self.notes();
        if typing {
            notes.insert(id);
        } else {
            notes.remove(&id);
        }
    }

    fn is_note_being_typed(&self, id: i64) -> bool {
        self.notes().contains(&id)
    }

    fn notes(&self) -> MutexGuard<'_, HashSet<i64>> {
        self.notes_being_typed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn stop_requested(&self) -> bool {
        self.state().stop
    }

    #[cfg(test)]
    fn is_running(&self) -> bool {
        self.state().running
    }
}

struct CleanupGuard<'a>(&'a CleanupLock);

impl Drop for CleanupGuard<'_> {
    fn drop(&mut self) {
        *self.0.state() = RunState::default();
    }
}

#[derive(Debug)]
pub enum CleanupError {
    Busy,
    MoreDue(KindUsage),
    Unopened,
    Library(LibraryError),
}

impl std::fmt::Display for CleanupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("a cleanup is already running"),
            Self::MoreDue(due) => write!(
                f,
                "More is due now than when you confirmed: {} {}. Check what Clean up removes and confirm again.",
                due.count,
                if due.count == 1 { "item" } else { "items" }
            ),
            Self::Unopened => f.write_str(
                "The Library's database could not be opened, so Grab-it cannot tell which items are starred, tagged or noted. Nothing was removed.",
            ),
            Self::Library(err) => write!(f, "{err}"),
        }
    }
}

impl From<LibraryError> for CleanupError {
    fn from(err: LibraryError) -> Self {
        Self::Library(err)
    }
}

pub type KeepRules<'a> = dyn Fn() -> Retention + 'a;

#[allow(clippy::too_many_arguments)]
pub fn cleanup(
    running: &CleanupLock,
    library: &LibraryState,
    keep: &KeepRules<'_>,
    now_ms: i64,
    remove: &RemoveFiles<'_>,
    progress: &mut dyn FnMut(Progress),
    confirmed: Option<KindUsage>,
) -> Result<Cleaned, CleanupError> {
    if library.is_temporary() {
        return Err(CleanupError::Unopened);
    }
    let _guard = running.try_begin().ok_or(CleanupError::Busy)?;
    let retention = keep();
    let items = due(&library.lock(), &retention, now_ms)?;
    let total = items.len() as u32;
    if let Some(confirmed) = confirmed {
        let found = KindUsage {
            count: total,
            bytes: items.iter().map(|item| item.bytes.unwrap_or(0)).sum(),
        };
        if found.count > confirmed.count || found.bytes > confirmed.bytes {
            return Err(CleanupError::MoreDue(found));
        }
    }
    let mut cleaned = Cleaned::default();
    let mut joined = Joined::default();
    for (index, item) in items.into_iter().enumerate() {
        if running.stop_requested() {
            break;
        }
        let shot = match library.lock().get(item.id) {
            Ok(shot) => Some(shot),
            Err(LibraryError::NotFound(_)) => None,
            Err(err) => return Err(err.into()),
        };
        let retention = keep();
        let removal = retention.removal;
        if let Some(shot) = shot.filter(|shot| {
            is_old(shot, &retention, now_ms)
                && is_proven(shot)
                && !is_protected(shot)
                && !running.is_note_being_typed(shot.id)
                && !is_joined(shot, &mut joined)
        }) {
            match remove(&trashed_files(&shot), removal) {
                Ok(()) => {
                    if let Err(err) = remove_if_present(&shot.thumb_path) {
                        eprintln!(
                            "Grab-it: could not delete {}: {err}",
                            shot.thumb_path.display()
                        );
                    }
                    match removal {
                        Removal::Trash => library.lock().trashed(shot.id)?,
                        Removal::Permanent => library.lock().forget(shot.id)?,
                    }
                    cleaned.count += 1;
                    cleaned.bytes += shot.bytes.unwrap_or(0);
                }
                Err(err) => {
                    cleaned.failed += 1;
                    eprintln!(
                        "Grab-it: cleanup could not remove {}: {err}",
                        shot.path.display()
                    );
                }
            }
        }
        progress(Progress {
            done: index as u32 + 1,
            total,
            bytes: cleaned.bytes,
        });
    }
    running.last_failed.store(cleaned.failed, Ordering::SeqCst);
    Ok(cleaned)
}

pub fn start(app: &AppHandle, save_folder: PathBuf) {
    app.manage(CleanupLock::default());
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("grab-it-cleanup".into())
        .spawn(move || {
            crate::library::clean_up_unfinished(&app, &save_folder);
            crate::library::rescan_now(&app, &save_folder);
            crate::library::sweep_media_caches(&app);
            let mut last = now_ms();
            clean_up_automatically(&app);
            loop {
                std::thread::sleep(CHECK_EVERY);
                if now_ms() - last >= DAY_MS {
                    last = now_ms();
                    clean_up_automatically(&app);
                }
            }
        });
    if let Err(err) = spawned {
        eprintln!("Grab-it: could not start cleanup: {err}");
    }
}

pub fn clean_up_automatically(app: &AppHandle) {
    let saved = || lock(&app.state::<SettingsState>()).get().retention;
    let retention = saved();
    if retention.image.is_none() && retention.gif.is_none() && retention.video.is_none() {
        return;
    }
    match clean_up(app, &saved, None) {
        Ok(cleaned) if cleaned.count > 0 || cleaned.failed > 0 => {
            let _ = app.emit(LIBRARY_CLEANED_EVENT, cleaned);
        }
        Ok(_) | Err(CleanupError::Busy) => {}
        Err(err) => eprintln!("Grab-it: cleanup failed: {err}"),
    }
}

fn clean_up(
    app: &AppHandle,
    keep: &KeepRules<'_>,
    confirmed: Option<KindUsage>,
) -> Result<Cleaned, CleanupError> {
    let (Some(running), Some(library)) = (
        app.try_state::<CleanupLock>(),
        app.try_state::<LibraryState>(),
    ) else {
        return Ok(Cleaned::default());
    };
    let remove = |files: &[PathBuf], removal: Removal| -> io::Result<()> {
        if let Some(main) = files.first()
            && is_in_use(app, main)
        {
            return Err(io::Error::other(
                "it is open in an editor or still recording",
            ));
        }
        if let (Some(main), Some(transcribing)) = (
            files.first(),
            app.try_state::<crate::transcribe::TranscribeState>(),
        ) {
            transcribing.cancel_for(main);
        }
        remove_files(files, removal)
    };
    let result = cleanup(
        &running,
        &library,
        keep,
        now_ms(),
        &remove,
        &mut |progress| {
            let _ = app.emit(CLEANUP_PROGRESS_EVENT, progress);
        },
        confirmed,
    );
    match &result {
        Err(CleanupError::Busy) => {}
        Err(CleanupError::MoreDue(_) | CleanupError::Unopened) => {
            let _ = app.emit(CLEANUP_DONE_EVENT, Cleaned::default());
        }
        Ok(cleaned) => {
            let _ = app.emit(CLEANUP_DONE_EVENT, cleaned);
            if cleaned.count > 0 {
                crate::library::sweep_media_caches(app);
                let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
            }
        }
        Err(_) => {
            let _ = app.emit(CLEANUP_DONE_EVENT, Cleaned::default());
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        }
    }
    result
}

#[tauri::command]
#[specta::specta]
pub async fn library_clean_up(
    removal: Removal,
    confirmed: KindUsage,
    retention: Option<Retention>,
    app: AppHandle,
) -> Result<Cleaned, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let keep = || Retention {
            removal,
            ..retention.unwrap_or_else(|| lock(&app.state::<SettingsState>()).get().retention)
        };
        clean_up(&app, &keep, Some(confirmed))
    })
    .await
    .map_err(|err| err.to_string())?
    .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn library_stop_clean_up(app: AppHandle) {
    if let Some(running) = app.try_state::<CleanupLock>() {
        running.request_stop();
    }
}

#[tauri::command]
#[specta::specta]
pub fn library_note_typing(id: i64, typing: bool, app: AppHandle) {
    if let Some(cleanup) = app.try_state::<CleanupLock>() {
        cleanup.set_note_being_typed(id, typing);
    }
}

pub(crate) fn is_in_use(app: &AppHandle, path: &Path) -> bool {
    let recording = crate::record::session(app)
        .is_some_and(|session| crate::library::same_file(session.path(), path));
    recording
        || app
            .try_state::<crate::editor::EditorState>()
            .is_some_and(|editors| editors.label_for(path).is_some())
        || app
            .try_state::<crate::recording_editor::RecordingEditorState>()
            .is_some_and(|editors| editors.label_for(path).is_some() || editors.is_exporting(path))
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_storage(
    candidate: Option<Retention>,
    app: AppHandle,
    state: State<'_, LibraryState>,
    settings: State<'_, SettingsState>,
) -> Result<LibraryStorage, String> {
    let retention = candidate.unwrap_or_else(|| lock(&settings).get().retention);
    let (usage, (due, unproven)) = {
        let temporary = state.is_temporary();
        let library = state.lock();
        let usage = usage(&library).map_err(|err| err.to_string())?;
        let due = if temporary {
            (Usage::default(), 0)
        } else {
            due_usage(&library, &retention, now_ms()).map_err(|err| err.to_string())?
        };
        (usage, due)
    };
    let disk = disk_space(&current_save_folder(&app));
    Ok(LibraryStorage {
        image: usage.image,
        gif: usage.gif,
        video: usage.video,
        disk,
        due,
        unproven,
        failed: app
            .try_state::<CleanupLock>()
            .map_or(0, |cleanup| cleanup.last_failed.load(Ordering::SeqCst)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::PreparedShot;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn item(kind: ShotKind, name: &str, bytes: Option<u64>) -> PreparedShot {
        let path = PathBuf::from(format!("/nowhere/{name}"));
        PreparedShot {
            kind,
            thumb_path: PathBuf::from(format!("/nowhere/thumbs/{name}.png")),
            path,
            captured_at: 0,
            mode: None,
            app: None,
            window_title: None,
            width: 10,
            height: 10,
            duration_ms: None,
            bytes,
        }
    }

    #[test]
    fn an_empty_library_uses_nothing() {
        let library = Library::open_in_memory().unwrap();
        assert_eq!(usage(&library).unwrap(), Usage::default());
    }

    #[test]
    fn usage_counts_and_sizes_each_kind() {
        let mut library = Library::open_in_memory().unwrap();
        library
            .insert(&item(ShotKind::Image, "a.png", Some(1_000)))
            .unwrap();
        library
            .insert(&item(ShotKind::Image, "b.png", Some(2_500)))
            .unwrap();
        library
            .insert(&item(ShotKind::Image, "c.png", None))
            .unwrap();
        library
            .insert(&item(ShotKind::Gif, "d.gif", Some(40_000)))
            .unwrap();
        library
            .insert(&item(ShotKind::Video, "e.mp4", Some(9_000_000)))
            .unwrap();
        library
            .insert(&item(ShotKind::Video, "f.mp4", Some(1_000_000)))
            .unwrap();

        assert_eq!(
            usage(&library).unwrap(),
            Usage {
                image: KindUsage {
                    count: 3,
                    bytes: 3_500,
                },
                gif: KindUsage {
                    count: 1,
                    bytes: 40_000,
                },
                video: KindUsage {
                    count: 2,
                    bytes: 10_000_000,
                },
            }
        );
    }

    #[test]
    fn usage_serializes_for_the_library_window() {
        let storage = LibraryStorage {
            image: KindUsage {
                count: 2,
                bytes: 30,
            },
            gif: KindUsage::default(),
            video: KindUsage::default(),
            disk: Some(DiskSpace {
                free: 5,
                total: 100,
            }),
            due: Usage {
                gif: KindUsage {
                    count: 1,
                    bytes: 10,
                },
                ..Usage::default()
            },
            unproven: 2,
            failed: 4,
        };
        assert_eq!(
            serde_json::to_value(storage).unwrap(),
            serde_json::json!({
                "image": { "count": 2, "bytes": 30 },
                "gif": { "count": 0, "bytes": 0 },
                "video": { "count": 0, "bytes": 0 },
                "disk": { "free": 5, "total": 100 },
                "due": {
                    "image": { "count": 0, "bytes": 0 },
                    "gif": { "count": 1, "bytes": 10 },
                    "video": { "count": 0, "bytes": 0 },
                },
                "unproven": 2,
                "failed": 4,
            })
        );
    }

    const NOW: i64 = 1_000 * DAY_MS;

    fn aged(library: &mut Library, dir: &Path, kind: ShotKind, name: &str, days_old: i64) -> Shot {
        let path = dir.join(name);
        std::fs::write(&path, b"item").unwrap();
        let thumb_path = dir.join(format!("{name}.thumb.png"));
        std::fs::write(&thumb_path, b"thumb").unwrap();
        library
            .insert(&PreparedShot {
                kind,
                path,
                thumb_path,
                captured_at: NOW - days_old * DAY_MS,
                mode: Some("region".into()),
                app: None,
                window_title: None,
                width: 10,
                height: 10,
                duration_ms: None,
                bytes: Some(100),
            })
            .unwrap()
    }

    fn keep(image: Option<u32>, gif: Option<u32>, video: Option<u32>) -> Retention {
        Retention {
            image,
            gif,
            video,
            removal: Removal::Trash,
        }
    }

    fn always(retention: &Retention, removal: Removal) -> impl Fn() -> Retention {
        let fixed = Retention {
            removal,
            ..*retention
        };
        move || fixed
    }

    fn ids(shots: &[Shot]) -> Vec<i64> {
        shots.iter().map(|shot| shot.id).collect()
    }

    #[test]
    fn items_older_than_their_kinds_keep_setting_are_due() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let old_image = aged(&mut library, dir.path(), ShotKind::Image, "a.png", 40);
        let _new_image = aged(&mut library, dir.path(), ShotKind::Image, "b.png", 20);
        let old_gif = aged(&mut library, dir.path(), ShotKind::Gif, "c.gif", 8);
        let _new_gif = aged(&mut library, dir.path(), ShotKind::Gif, "d.gif", 6);
        let _old_video = aged(&mut library, dir.path(), ShotKind::Video, "e.mp4", 900);

        let retention = keep(Some(30), Some(7), None);
        assert_eq!(
            ids(&due(&library, &retention, NOW).unwrap()),
            vec![old_image.id, old_gif.id]
        );
        assert_eq!(
            due_usage(&library, &retention, NOW).unwrap().0,
            Usage {
                image: KindUsage {
                    count: 1,
                    bytes: 100,
                },
                gif: KindUsage {
                    count: 1,
                    bytes: 100,
                },
                video: KindUsage::default(),
            }
        );
    }

    #[test]
    fn zero_days_makes_every_unprotected_item_of_a_kind_due() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let old_video = aged(&mut library, dir.path(), ShotKind::Video, "a.mp4", 900);
        let new_video = aged(&mut library, dir.path(), ShotKind::Video, "b.mp4", 0);
        let _image = aged(&mut library, dir.path(), ShotKind::Image, "c.png", 900);

        let retention = keep(None, None, Some(0));
        assert_eq!(
            ids(&due(&library, &retention, NOW).unwrap()),
            vec![old_video.id, new_video.id]
        );
    }

    #[test]
    fn nothing_is_due_when_everything_is_kept_forever() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        aged(&mut library, dir.path(), ShotKind::Image, "a.png", 5_000);
        aged(&mut library, dir.path(), ShotKind::Video, "b.mp4", 5_000);
        assert!(
            due(&library, &Retention::default(), NOW)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn starred_tagged_noted_and_edited_items_are_never_due() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let starred = aged(&mut library, dir.path(), ShotKind::Image, "star.png", 90);
        library.set_keep(starred.id, true).unwrap();
        let tagged = aged(&mut library, dir.path(), ShotKind::Image, "tag.png", 90);
        library.set_tags(tagged.id, &["receipts".into()]).unwrap();
        let noted = aged(&mut library, dir.path(), ShotKind::Image, "note.png", 90);
        library.set_notes(noted.id, "the invoice").unwrap();
        let annotated = aged(&mut library, dir.path(), ShotKind::Image, "ann.png", 90);
        std::fs::write(crate::capture::annotations_path(&annotated.path), "{}").unwrap();
        let edited = aged(&mut library, dir.path(), ShotKind::Video, "cut.mp4", 90);
        std::fs::write(crate::recording_editor::edits_path(&edited.path), "{}").unwrap();
        let blank = aged(&mut library, dir.path(), ShotKind::Image, "blank.png", 90);
        library.set_notes(blank.id, "   ").unwrap();
        let described = aged(&mut library, dir.path(), ShotKind::Image, "ai.png", 90);
        library
            .set_ai_description(
                described.id,
                &crate::library::AiDescription {
                    description: "A receipt.".into(),
                    category: "receipt".into(),
                    tags: vec!["receipts".into()],
                },
                "test-model",
            )
            .unwrap();
        let plain = aged(&mut library, dir.path(), ShotKind::Video, "plain.mp4", 90);

        let retention = keep(Some(30), Some(30), Some(30));
        assert_eq!(
            ids(&due(&library, &retention, NOW).unwrap()),
            vec![blank.id, described.id, plain.id]
        );
        let described = library.get(described.id).unwrap();
        assert_eq!(described.ai_tags, vec!["receipts".to_string()]);
        assert!(!is_protected(&described));
        for id in [starred.id, tagged.id, noted.id] {
            assert!(is_protected(&library.get(id).unwrap()));
        }
        assert!(is_protected(&library.get(annotated.id).unwrap()));
        assert!(is_protected(&library.get(edited.id).unwrap()));
        assert!(!is_protected(&library.get(plain.id).unwrap()));
    }

    #[test]
    fn unstarring_makes_an_item_due_again() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = aged(&mut library, dir.path(), ShotKind::Gif, "a.gif", 90);
        assert!(library.set_keep(shot.id, true).unwrap().keep);
        let retention = keep(None, Some(30), None);
        assert!(due(&library, &retention, NOW).unwrap().is_empty());
        assert!(!library.set_keep(shot.id, false).unwrap().keep);
        assert_eq!(ids(&due(&library, &retention, NOW).unwrap()), vec![shot.id]);
    }

    #[test]
    fn nothing_is_cleaned_up_when_the_database_cannot_be_opened() {
        for contents in [&b"this is not a database, or is a damaged one"[..], b""] {
            let dir = TempDir::new().unwrap();
            let db = dir.path().join(crate::library::LIBRARY_FILE);
            std::fs::write(&db, contents).unwrap();
            if contents.is_empty() {
                let conn = rusqlite::Connection::open(&db).unwrap();
                conn.pragma_update(None, "user_version", 99).unwrap();
            }
            let recordings = dir.path().join(crate::record::RECORDINGS_DIR);
            std::fs::create_dir(&recordings).unwrap();
            let starred = recordings.join("starred.mp4");
            std::fs::write(&starred, b"video").unwrap();

            let state = crate::library::open_for_app(dir.path());
            state.rescan(dir.path(), None).unwrap();
            assert_eq!(state.lock().count().unwrap(), 1);
            let result = cleanup(
                &CleanupLock::default(),
                &state,
                &always(&keep(None, None, Some(0)), Removal::Permanent),
                NOW,
                &remove_files,
                &mut |_| {},
                None,
            );
            assert!(matches!(result, Err(CleanupError::Unopened)));
            assert!(starred.exists());
        }
    }

    #[test]
    fn a_recording_joined_into_another_is_never_removed() {
        use crate::recording_editor::write_edits;
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shown = aged(&mut library, dir.path(), ShotKind::Video, "a.mp4", 90);
        let used = aged(&mut library, dir.path(), ShotKind::Video, "b.mp4", 80);
        let first = aged(&mut library, dir.path(), ShotKind::Video, "c.mp4", 70);
        let late = aged(&mut library, dir.path(), ShotKind::Video, "d.mp4", 60);
        let join = |name: &str| {
            let clip = |id: &str, source: &str| serde_json::json!({ "id": id, "source": source, "startMs": 0, "endMs": 900 });
            let edits = serde_json::json!({
                "version": 2,
                "clips": [clip("own", "a.mp4"), clip("other", name)],
            });
            write_edits(&shown.path, &edits).unwrap();
        };
        join("b.mp4");
        let retention = keep(None, None, Some(0));
        assert_eq!(
            ids(&due(&library, &retention, NOW).unwrap()),
            vec![first.id, late.id]
        );

        let state = LibraryState::new(library);
        let remove = |files: &[PathBuf], removal: Removal| -> io::Result<()> {
            join("d.mp4");
            remove_files(files, removal)
        };
        let cleaned = cleanup(
            &CleanupLock::default(),
            &state,
            &always(&retention, Removal::Permanent),
            NOW,
            &remove,
            &mut |_| {},
            None,
        )
        .unwrap();
        assert_eq!(cleaned.count, 1);
        assert!(!first.path.exists());
        assert!(late.path.exists(), "it was joined during the run");
        assert!(used.path.exists());
    }

    type RemoveCall = (Vec<PathBuf>, Removal);

    fn clean(
        library: &LibraryState,
        retention: &Retention,
        removal: Removal,
    ) -> (Cleaned, Vec<RemoveCall>, Vec<Progress>) {
        let calls = std::sync::Mutex::new(Vec::new());
        let remove = |files: &[PathBuf], removal: Removal| -> io::Result<()> {
            calls.lock().unwrap().push((files.to_vec(), removal));
            remove_files(files, Removal::Permanent)
        };
        let mut seen = Vec::new();
        let cleaned = cleanup(
            &CleanupLock::default(),
            library,
            &always(retention, removal),
            NOW,
            &remove,
            &mut |progress| seen.push(progress),
            None,
        )
        .unwrap();
        (cleaned, calls.into_inner().unwrap(), seen)
    }

    #[test]
    fn cleanup_moves_due_items_to_the_trash_and_forgets_them() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let old = aged(&mut library, dir.path(), ShotKind::Video, "old.mp4", 60);
        let cursor = crate::record::cursor_path(&old.path);
        std::fs::write(&cursor, "[]").unwrap();
        let sound = crate::record::sound_path(&old.path);
        std::fs::write(&sound, "m4a").unwrap();
        let kept = aged(&mut library, dir.path(), ShotKind::Video, "new.mp4", 10);
        let state = LibraryState::new(library);

        let (cleaned, calls, progress) = clean(&state, &keep(None, None, Some(30)), Removal::Trash);

        assert_eq!(
            cleaned,
            Cleaned {
                count: 1,
                bytes: 100,
                failed: 0,
            }
        );
        assert_eq!(calls.len(), 1);
        let (files, removal) = &calls[0];
        assert_eq!(removal, &Removal::Trash);
        assert_eq!(files[0], old.path, "the main file goes first");
        assert!(files.contains(&cursor));
        assert!(files.contains(&sound));
        assert!(
            !files.contains(&old.thumb_path),
            "the thumbnail is not put in the Trash"
        );
        assert!(!old.thumb_path.exists(), "the thumbnail is deleted");
        assert_eq!(
            progress,
            vec![Progress {
                done: 1,
                total: 1,
                bytes: 100,
            }]
        );
        let library = state.lock();
        assert!(matches!(
            library.get(old.id),
            Err(LibraryError::NotFound(_))
        ));
        assert!(library.get(kept.id).is_ok());
        assert!(kept.path.exists());
    }

    #[test]
    fn cleanup_can_delete_permanently() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let old = aged(&mut library, dir.path(), ShotKind::Image, "old.png", 400);
        let meta = crate::capture::meta_path(&old.path);
        std::fs::write(&meta, r#"{"capturedAt":"2026-03-07T09:05:01Z"}"#).unwrap();
        let state = LibraryState::new(library);

        let (cleaned, calls, _) = clean(&state, &keep(Some(365), None, None), Removal::Permanent);

        assert_eq!(cleaned.count, 1);
        assert_eq!(calls[0].1, Removal::Permanent);
        assert!(!old.path.exists());
        assert!(!meta.exists());
        assert_eq!(state.lock().count().unwrap(), 0);
    }

    #[test]
    fn remove_files_deletes_permanently_and_skips_missing_files() {
        let dir = TempDir::new().unwrap();
        let main = dir.path().join("a.png");
        std::fs::write(&main, b"x").unwrap();
        let missing = dir.path().join("a.meta.json");
        let assets = crate::capture::assets_dir(&main);
        std::fs::create_dir(&assets).unwrap();
        std::fs::write(assets.join("added.png"), b"x").unwrap();
        remove_files(&[main.clone(), missing, assets.clone()], Removal::Permanent).unwrap();
        assert!(!main.exists());
        assert!(!assets.exists());
        remove_files(&[dir.path().join("gone.png")], Removal::Trash).unwrap();
    }

    #[test]
    fn an_item_whose_file_cannot_be_removed_stays() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let old = aged(&mut library, dir.path(), ShotKind::Gif, "old.gif", 60);
        let state = LibraryState::new(library);
        let refuse =
            |_: &[PathBuf], _: Removal| -> io::Result<()> { Err(io::Error::other("in use")) };
        let running = CleanupLock::default();
        let cleaned = cleanup(
            &running,
            &state,
            &always(&keep(None, Some(30), None), Removal::Trash),
            NOW,
            &refuse,
            &mut |_| {},
            None,
        )
        .unwrap();
        assert_eq!(
            cleaned,
            Cleaned {
                failed: 1,
                ..Cleaned::default()
            }
        );
        assert_eq!(running.last_failed.load(Ordering::SeqCst), 1);
        assert!(state.lock().get(old.id).is_ok());
        assert!(old.thumb_path.exists());
    }

    #[test]
    fn an_item_starred_after_the_list_was_made_is_spared() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let first = aged(&mut library, dir.path(), ShotKind::Image, "a.png", 60);
        let second = aged(&mut library, dir.path(), ShotKind::Image, "b.png", 50);
        let state = LibraryState::new(library);
        let remove = |files: &[PathBuf], removal: Removal| -> io::Result<()> {
            if files[0] == first.path {
                state.lock().set_keep(second.id, true).unwrap();
            }
            remove_files(files, removal)
        };
        let cleaned = cleanup(
            &CleanupLock::default(),
            &state,
            &always(&keep(Some(30), None, None), Removal::Permanent),
            NOW,
            &remove,
            &mut |_| {},
            None,
        )
        .unwrap();
        assert_eq!(cleaned.count, 1);
        assert!(state.lock().get(second.id).is_ok());
        assert!(second.path.exists());
    }

    #[test]
    fn a_capture_is_spared_while_its_note_is_typed() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let first = aged(&mut library, dir.path(), ShotKind::Image, "a.png", 60);
        let second = aged(&mut library, dir.path(), ShotKind::Image, "b.png", 50);
        let state = LibraryState::new(library);
        let running = CleanupLock::default();
        let clean = |remove: &RemoveFiles<'_>| {
            cleanup(
                &running,
                &state,
                &always(&keep(Some(30), None, None), Removal::Permanent),
                NOW,
                remove,
                &mut |_| {},
                None,
            )
            .unwrap()
        };
        let cleaned = clean(&|files, removal| {
            running.set_note_being_typed(second.id, true);
            remove_files(files, removal)
        });
        assert_eq!((cleaned.count, cleaned.failed), (1, 0));
        assert!(!first.path.exists());
        assert!(second.path.exists());

        running.set_note_being_typed(second.id, false);
        assert_eq!(clean(&remove_files).count, 1);
        assert!(!second.path.exists());
    }

    #[test]
    fn cleanup_leaves_files_grab_it_did_not_make() {
        let dir = TempDir::new().unwrap();
        let put = |name: &str| {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if name.ends_with("png") {
                image::RgbaImage::new(4, 4).save(&path).unwrap();
            } else {
                std::fs::write(&path, b"frames").unwrap();
            }
            path
        };
        let others = [
            "recordings/Wedding 2019.mp4",
            "recordings/2024-05-01 20-15-33.mp4",
            "recordings/party.gif",
            "originals/scan of passport.png",
        ]
        .map(put);
        let own = [
            "recordings/2026-03-07 09-05-01.mp4",
            "recordings/demo.mp4",
            "recordings/2026-03-07 09-05-01 (edited).mp4",
            "recordings/Grab-it 2026-03-07 09-05-02.mp4",
            "recordings/2026-03-07 09-05-03 \u{2013} Firefox.gif",
        ]
        .map(put);
        for video in &own[..2] {
            std::fs::write(crate::record::cursor_path(video), b"{}").unwrap();
        }
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        library
            .connection()
            .execute("UPDATE shots SET mode = NULL", [])
            .unwrap();
        library.rescan(dir.path()).unwrap();
        let everything = keep(Some(0), Some(0), Some(0));
        let (usage, unproven) = due_usage(&library, &everything, NOW).unwrap();
        assert_eq!((usage.video.count, usage.gif.count), (4, 1));
        assert_eq!(usage.image.count, 0);
        assert_eq!(unproven, 4);

        let state = LibraryState::new(library);
        let cleaned = cleanup(
            &CleanupLock::default(),
            &state,
            &always(&everything, Removal::Permanent),
            NOW,
            &remove_files,
            &mut |_| {},
            None,
        )
        .unwrap();

        assert_eq!(cleaned.count, 5);
        assert!(others.iter().all(|path| path.is_file()));
        assert!(!own.iter().any(|path| path.exists()));
    }

    #[test]
    fn a_recording_stays_due_after_a_new_name_and_as_a_copy() {
        let dir = TempDir::new().unwrap();
        let gif = dir.path().join("recordings/2026-03-07 09-05-01.gif");
        std::fs::create_dir_all(gif.parent().unwrap()).unwrap();
        std::fs::write(&gif, b"frames").unwrap();
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let id = library.list(0, 9).unwrap().shots[0].id;
        library.rename(id, "demo").unwrap();
        let state = LibraryState::new(library);
        state.duplicate(id).unwrap();
        state.rescan(dir.path(), None).unwrap();
        let due = due(&state.lock(), &keep(None, Some(0), None), NOW).unwrap();
        assert_eq!(due.len(), 2);
    }

    #[test]
    fn each_item_is_removed_by_the_settings_of_that_moment() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        for (name, days) in [("a.png", 90), ("b.png", 80), ("c.png", 40)] {
            aged(&mut library, dir.path(), ShotKind::Image, name, days);
        }
        let state = LibraryState::new(library);
        let saved = std::cell::Cell::new(Retention {
            removal: Removal::Permanent,
            ..keep(Some(30), None, None)
        });
        let used = Mutex::new(Vec::new());
        let cleaned = cleanup(
            &CleanupLock::default(),
            &state,
            &|| saved.get(),
            NOW,
            &|files: &[PathBuf], removal: Removal| {
                used.lock().unwrap().push(removal);
                remove_files(files, Removal::Permanent)
            },
            &mut |_| saved.set(keep(Some(60), None, None)),
            None,
        )
        .unwrap();

        assert_eq!(cleaned.count, 2);
        assert_eq!(
            used.into_inner().unwrap(),
            [Removal::Permanent, Removal::Trash]
        );
        assert!(dir.path().join("c.png").exists(), "it is kept for 60 days");
    }

    #[test]
    fn stop_ends_a_cleanup_before_the_next_item() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        for name in ["a.png", "b.png", "c.png"] {
            aged(&mut library, dir.path(), ShotKind::Image, name, 60);
        }
        let state = LibraryState::new(library);
        let running = CleanupLock::default();
        let mut seen = Vec::new();
        let cleaned = cleanup(
            &running,
            &state,
            &always(&keep(Some(30), None, None), Removal::Permanent),
            NOW,
            &remove_files,
            &mut |progress| {
                seen.push(progress);
                assert!(running.request_stop(), "a running cleanup can be stopped");
            },
            None,
        )
        .unwrap();
        assert_eq!(cleaned.count, 1);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].total, 3);
        assert_eq!(state.lock().count().unwrap(), 2);
    }

    #[test]
    fn one_cleanup_runs_at_a_time() {
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let running = CleanupLock::default();
        let held = running.try_begin().expect("the first cleanup starts");
        assert!(running.is_running());
        let busy = cleanup(
            &running,
            &state,
            &always(&Retention::default(), Removal::Trash),
            NOW,
            &remove_files,
            &mut |_| {},
            None,
        );
        assert!(matches!(busy, Err(CleanupError::Busy)));
        drop(held);
        assert!(!running.is_running());
        assert!(
            cleanup(
                &running,
                &state,
                &always(&Retention::default(), Removal::Trash),
                NOW,
                &remove_files,
                &mut |_| {},
                None,
            )
            .is_ok()
        );
    }

    #[test]
    fn every_item_a_cleanup_looks_at_is_reported() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        aged(&mut library, dir.path(), ShotKind::Image, "a.png", 60);
        let spared = aged(&mut library, dir.path(), ShotKind::Image, "b.png", 50);
        aged(&mut library, dir.path(), ShotKind::Gif, "c.gif", 40);
        let state = LibraryState::new(library);
        let remove = |files: &[PathBuf], removal: Removal| -> io::Result<()> {
            if files[0] == spared.path {
                return Err(io::Error::other("open in an editor"));
            }
            remove_files(files, removal)
        };
        let mut seen = Vec::new();
        let cleaned = cleanup(
            &CleanupLock::default(),
            &state,
            &always(&keep(Some(30), Some(30), None), Removal::Permanent),
            NOW,
            &remove,
            &mut |progress| seen.push(progress),
            None,
        )
        .unwrap();

        assert_eq!(
            cleaned,
            Cleaned {
                count: 2,
                bytes: 200,
                failed: 1,
            }
        );
        assert_eq!(
            seen,
            vec![
                Progress {
                    done: 1,
                    total: 3,
                    bytes: 100,
                },
                Progress {
                    done: 2,
                    total: 3,
                    bytes: 100,
                },
                Progress {
                    done: 3,
                    total: 3,
                    bytes: 200,
                },
            ]
        );
    }

    #[test]
    fn progress_serializes_for_the_windows() {
        assert_eq!(
            serde_json::to_value(Progress {
                done: 2,
                total: 5,
                bytes: 300,
            })
            .unwrap(),
            serde_json::json!({ "done": 2, "total": 5, "bytes": 300 })
        );
        assert_eq!(
            serde_json::to_value(Cleaned {
                count: 1,
                bytes: 100,
                failed: 2,
            })
            .unwrap(),
            serde_json::json!({ "count": 1, "bytes": 100, "failed": 2 })
        );
    }

    #[test]
    fn a_stop_asked_for_mid_run_ends_only_that_run() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        for name in ["a.png", "b.png", "c.png", "d.png"] {
            aged(&mut library, dir.path(), ShotKind::Image, name, 60);
        }
        let state = LibraryState::new(library);
        let running = CleanupLock::default();
        let mut seen = Vec::new();
        let removed = std::sync::atomic::AtomicU32::new(0);
        let cleaned = cleanup(
            &running,
            &state,
            &always(&keep(Some(30), None, None), Removal::Trash),
            NOW,
            &|files: &[PathBuf], _: Removal| {
                if removed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                    assert!(running.request_stop(), "a running cleanup can be stopped");
                }
                remove_files(files, Removal::Permanent)
            },
            &mut |progress| seen.push(progress),
            None,
        )
        .unwrap();

        assert_eq!(cleaned.count, 2);
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].done, 2);
        assert_eq!(seen[1].total, 4);
        assert_eq!(state.lock().count().unwrap(), 2);
        assert!(!running.stop_requested(), "the stop ends with its run");

        let rest = cleanup(
            &running,
            &state,
            &always(&keep(Some(30), None, None), Removal::Permanent),
            NOW,
            &remove_files,
            &mut |_| {},
            None,
        )
        .unwrap();
        assert_eq!(rest.count, 2);
        assert_eq!(state.lock().count().unwrap(), 0);
    }

    #[test]
    fn a_stop_that_comes_after_a_run_ends_is_dropped() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        for name in ["a.png", "b.png"] {
            aged(&mut library, dir.path(), ShotKind::Image, name, 60);
        }
        let state = LibraryState::new(library);
        let running = CleanupLock::default();
        assert!(!running.request_stop());
        assert!(!running.stop_requested());

        let cleaned = cleanup(
            &running,
            &state,
            &always(&keep(Some(30), None, None), Removal::Permanent),
            NOW,
            &remove_files,
            &mut |_| {},
            None,
        )
        .unwrap();
        assert_eq!(cleaned.count, 2, "the next run is not cut short");
    }

    #[test]
    fn a_stop_left_from_an_earlier_run_is_cleared_when_the_next_begins() {
        let running = CleanupLock::default();
        {
            let _first = running.try_begin().expect("the first cleanup starts");
            assert!(running.request_stop());
        }
        assert!(!running.stop_requested());
        let _second = running.try_begin().expect("the second cleanup starts");
        assert!(!running.stop_requested());
        assert!(running.request_stop());
        assert!(running.stop_requested());
    }

    #[test]
    fn a_busy_cleanup_leaves_the_stop_for_the_one_running() {
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let running = CleanupLock::default();
        let _held = running.try_begin().expect("the first cleanup starts");
        assert!(running.request_stop());
        let busy = cleanup(
            &running,
            &state,
            &always(&Retention::default(), Removal::Trash),
            NOW,
            &remove_files,
            &mut |_| {},
            None,
        );
        assert!(matches!(busy, Err(CleanupError::Busy)));
        assert!(running.stop_requested());
    }

    #[test]
    fn a_cleanup_removes_nothing_when_more_is_due_than_confirmed() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        aged(&mut library, dir.path(), ShotKind::Video, "a.mp4", 40);
        aged(&mut library, dir.path(), ShotKind::Video, "b.mp4", 10);
        let state = LibraryState::new(library);
        let shown = KindUsage {
            count: 1,
            bytes: 100,
        };
        let more = cleanup(
            &CleanupLock::default(),
            &state,
            &always(&keep(None, None, Some(7)), Removal::Permanent),
            NOW,
            &remove_files,
            &mut |_| {},
            Some(shown),
        );
        assert!(matches!(
            more,
            Err(CleanupError::MoreDue(KindUsage {
                count: 2,
                bytes: 200,
            }))
        ));
        assert_eq!(state.lock().count().unwrap(), 2, "nothing is removed");

        let cleaned = cleanup(
            &CleanupLock::default(),
            &state,
            &always(&keep(None, None, Some(30)), Removal::Permanent),
            NOW,
            &remove_files,
            &mut |_| {},
            Some(shown),
        )
        .unwrap();
        assert_eq!(cleaned.count, 1);
    }

    #[test]
    fn the_dialogs_confirmed_usage_deserializes() {
        let confirmed: KindUsage =
            serde_json::from_value(serde_json::json!({ "count": 3, "bytes": 42 })).unwrap();
        assert_eq!(
            confirmed,
            KindUsage {
                count: 3,
                bytes: 42,
            }
        );
    }

    #[test]
    fn disk_space_reads_the_folders_disk() {
        let dir = TempDir::new().unwrap();
        let disk = disk_space(dir.path()).expect("the temp folder's disk");
        assert!(disk.total > 0);
        assert!(disk.free <= disk.total);
    }

    #[test]
    fn a_folder_not_made_yet_is_measured_on_its_parents_disk() {
        let dir = TempDir::new().unwrap();
        let missing = dir.path().join("Grab-it").join("not yet");
        assert_eq!(
            disk_space(&missing).map(|disk| disk.total),
            disk_space(dir.path()).map(|disk| disk.total)
        );
    }
}
