use std::{
    collections::{HashMap, HashSet},
    fmt, fs,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use chrono::DateTime;
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, functions::FunctionFlags, params};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use unicode_normalization::UnicodeNormalization;

use crate::rt::{AppHandle, WebviewWindow};
use crate::{
    capture::{self, CaptureMeta, ORIGINALS_DIR},
    closing,
    commands::{SettingsState, lock},
    editor::EditorState,
    media::is_month_folder,
    ocr::OcrLine,
    record::RECORDINGS_DIR,
    transcribe::TranscribeState,
    unspaced::split_for_search,
    windows,
};

pub const LIBRARY_FILE: &str = "library.db";
pub const THUMBS_DIR: &str = "thumbs";
pub const THUMB_SIZE: u32 = 400;
pub const LIBRARY_CHANGED_EVENT: &str = "library-changed";
pub const MAX_PAGE: u32 = 500;
const WINDOWS_MAX_PATH: usize = 260;
const HANDED_OUT_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_TAG_CHARS: usize = 64;

macro_rules! fts_v3_row {
    ($id:literal) => {
        concat!(
            "INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title, ai_description, ai_tags)
            SELECT s.id, coalesce(s.ocr_text, ''),
                   coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), ''),
                   s.notes, coalesce(s.app, ''), coalesce(s.window_title, ''),
                   coalesce(s.ai_description, ''),
                   coalesce((SELECT group_concat(a.tag, ' ') FROM shot_ai_tags a WHERE a.shot_id = s.id), '')
            FROM shots s WHERE s.id = ",
            $id,
            ";"
        )
    };
}

macro_rules! fts_split_row {
    ($id:literal) => {
        concat!(
            "INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title, ai_description, ai_tags)
            SELECT s.id, split_for_search(coalesce(s.ocr_text, '')),
                   split_for_search(coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), '')),
                   split_for_search(s.notes), split_for_search(coalesce(s.app, '')),
                   split_for_search(coalesce(s.window_title, '')),
                   split_for_search(coalesce(s.ai_description, '')),
                   split_for_search(coalesce((SELECT group_concat(a.tag, ' ') FROM shot_ai_tags a WHERE a.shot_id = s.id), ''))
            FROM shots s WHERE s.id = ",
            $id,
            ";"
        )
    };
}

pub(crate) const MIGRATIONS: &[&str] = &[
    "CREATE TABLE shots (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL UNIQUE,
        thumb_path TEXT NOT NULL,
        captured_at INTEGER NOT NULL,
        mode TEXT,
        app TEXT,
        window_title TEXT,
        width INTEGER NOT NULL DEFAULT 0,
        height INTEGER NOT NULL DEFAULT 0,
        notes TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX shots_newest ON shots (captured_at DESC, id DESC);
    CREATE TABLE shot_tags (
        shot_id INTEGER NOT NULL REFERENCES shots (id) ON DELETE CASCADE,
        tag TEXT NOT NULL COLLATE NOCASE,
        PRIMARY KEY (shot_id, tag)
    );
    CREATE INDEX shot_tags_tag ON shot_tags (tag);",
    "ALTER TABLE shots ADD COLUMN ocr_text TEXT;
    ALTER TABLE shots ADD COLUMN ocr_state INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX shots_ocr_queue ON shots (ocr_state, captured_at DESC, id DESC);
    CREATE VIRTUAL TABLE shots_fts USING fts5 (
        ocr_text, tags, notes, app, window_title,
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER shots_fts_insert AFTER INSERT ON shots BEGIN
        INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title)
        SELECT s.id, coalesce(s.ocr_text, ''),
               coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), ''),
               s.notes, coalesce(s.app, ''), coalesce(s.window_title, '')
        FROM shots s WHERE s.id = new.id;
    END;
    CREATE TRIGGER shots_fts_update AFTER UPDATE OF ocr_text, notes, app, window_title ON shots BEGIN
        DELETE FROM shots_fts WHERE rowid = old.id;
        INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title)
        SELECT s.id, coalesce(s.ocr_text, ''),
               coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), ''),
               s.notes, coalesce(s.app, ''), coalesce(s.window_title, '')
        FROM shots s WHERE s.id = new.id;
    END;
    CREATE TRIGGER shots_fts_delete AFTER DELETE ON shots BEGIN
        DELETE FROM shots_fts WHERE rowid = old.id;
    END;
    CREATE TRIGGER shot_tags_fts_insert AFTER INSERT ON shot_tags BEGIN
        DELETE FROM shots_fts WHERE rowid = new.shot_id;
        INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title)
        SELECT s.id, coalesce(s.ocr_text, ''),
               coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), ''),
               s.notes, coalesce(s.app, ''), coalesce(s.window_title, '')
        FROM shots s WHERE s.id = new.shot_id;
    END;
    CREATE TRIGGER shot_tags_fts_delete AFTER DELETE ON shot_tags BEGIN
        DELETE FROM shots_fts WHERE rowid = old.shot_id;
        INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title)
        SELECT s.id, coalesce(s.ocr_text, ''),
               coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), ''),
               s.notes, coalesce(s.app, ''), coalesce(s.window_title, '')
        FROM shots s WHERE s.id = old.shot_id;
    END;
    INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title)
    SELECT s.id, coalesce(s.ocr_text, ''),
           coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), ''),
           s.notes, coalesce(s.app, ''), coalesce(s.window_title, '')
    FROM shots s;",
    concat!(
        "ALTER TABLE shots ADD COLUMN ai_description TEXT;
        ALTER TABLE shots ADD COLUMN ai_category TEXT;
        ALTER TABLE shots ADD COLUMN ai_model TEXT;
        ALTER TABLE shots ADD COLUMN ai_state INTEGER NOT NULL DEFAULT 0;
        CREATE INDEX shots_ai_queue ON shots (ai_state, captured_at DESC, id DESC);
        CREATE INDEX shots_ai_category ON shots (ai_category);
        CREATE TABLE shot_ai_tags (
            shot_id INTEGER NOT NULL REFERENCES shots (id) ON DELETE CASCADE,
            tag TEXT NOT NULL COLLATE NOCASE,
            PRIMARY KEY (shot_id, tag)
        );
        CREATE INDEX shot_ai_tags_tag ON shot_ai_tags (tag);
        DROP TRIGGER shots_fts_insert;
        DROP TRIGGER shots_fts_update;
        DROP TRIGGER shots_fts_delete;
        DROP TRIGGER shot_tags_fts_insert;
        DROP TRIGGER shot_tags_fts_delete;
        DROP TABLE shots_fts;
        CREATE VIRTUAL TABLE shots_fts USING fts5 (
            ocr_text, tags, notes, app, window_title, ai_description, ai_tags,
            tokenize = 'unicode61 remove_diacritics 2'
        );
        CREATE TRIGGER shots_fts_insert AFTER INSERT ON shots BEGIN ",
        fts_v3_row!("new.id"),
        " END;
        CREATE TRIGGER shots_fts_update
        AFTER UPDATE OF ocr_text, notes, app, window_title, ai_description ON shots BEGIN
            DELETE FROM shots_fts WHERE rowid = old.id; ",
        fts_v3_row!("new.id"),
        " END;
        CREATE TRIGGER shots_fts_delete AFTER DELETE ON shots BEGIN
            DELETE FROM shots_fts WHERE rowid = old.id;
        END;
        CREATE TRIGGER shot_tags_fts_insert AFTER INSERT ON shot_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = new.shot_id; ",
        fts_v3_row!("new.shot_id"),
        " END;
        CREATE TRIGGER shot_tags_fts_delete AFTER DELETE ON shot_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = old.shot_id; ",
        fts_v3_row!("old.shot_id"),
        " END;
        CREATE TRIGGER shot_ai_tags_fts_insert AFTER INSERT ON shot_ai_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = new.shot_id; ",
        fts_v3_row!("new.shot_id"),
        " END;
        CREATE TRIGGER shot_ai_tags_fts_delete AFTER DELETE ON shot_ai_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = old.shot_id; ",
        fts_v3_row!("old.shot_id"),
        " END;
        INSERT INTO shots_fts (rowid, ocr_text, tags, notes, app, window_title, ai_description, ai_tags)
        SELECT s.id, coalesce(s.ocr_text, ''),
               coalesce((SELECT group_concat(t.tag, ' ') FROM shot_tags t WHERE t.shot_id = s.id), ''),
               s.notes, coalesce(s.app, ''), coalesce(s.window_title, ''), '', ''
        FROM shots s;"
    ),
    "ALTER TABLE shots ADD COLUMN kind TEXT NOT NULL DEFAULT 'image';
    ALTER TABLE shots ADD COLUMN duration_ms INTEGER;
    ALTER TABLE shots ADD COLUMN bytes INTEGER;
    CREATE INDEX shots_kind ON shots (kind, captured_at DESC, id DESC);",
    "ALTER TABLE shots ADD COLUMN keep INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE shots ADD COLUMN ocr_words TEXT;",
    "ALTER TABLE shots ADD COLUMN missing INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE shots ADD COLUMN modified_at INTEGER;",
    concat!(
        "DROP TRIGGER IF EXISTS shots_fts_insert;
        DROP TRIGGER IF EXISTS shots_fts_update;
        DROP TRIGGER IF EXISTS shot_tags_fts_insert;
        DROP TRIGGER IF EXISTS shot_tags_fts_delete;
        DROP TRIGGER IF EXISTS shot_ai_tags_fts_insert;
        DROP TRIGGER IF EXISTS shot_ai_tags_fts_delete;
        CREATE TRIGGER shots_fts_insert AFTER INSERT ON shots BEGIN ",
        fts_split_row!("new.id"),
        " END;
        CREATE TRIGGER shots_fts_update
        AFTER UPDATE OF ocr_text, notes, app, window_title, ai_description ON shots BEGIN
            DELETE FROM shots_fts WHERE rowid = old.id; ",
        fts_split_row!("new.id"),
        " END;
        CREATE TRIGGER shot_tags_fts_insert AFTER INSERT ON shot_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = new.shot_id; ",
        fts_split_row!("new.shot_id"),
        " END;
        CREATE TRIGGER shot_tags_fts_delete AFTER DELETE ON shot_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = old.shot_id; ",
        fts_split_row!("old.shot_id"),
        " END;
        CREATE TRIGGER shot_ai_tags_fts_insert AFTER INSERT ON shot_ai_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = new.shot_id; ",
        fts_split_row!("new.shot_id"),
        " END;
        CREATE TRIGGER shot_ai_tags_fts_delete AFTER DELETE ON shot_ai_tags BEGIN
            DELETE FROM shots_fts WHERE rowid = old.shot_id; ",
        fts_split_row!("old.shot_id"),
        " END;
        DELETE FROM shots_fts; ",
        fts_split_row!("s.id")
    ),
    "CREATE TABLE last_shot (id INTEGER NOT NULL);
    INSERT INTO last_shot SELECT coalesce(max(id), 0) FROM shots;
    CREATE TRIGGER shots_last_id AFTER INSERT ON shots BEGIN
        UPDATE last_shot SET id = new.id WHERE id < new.id;
    END;",
    concat!(
        "DROP TABLE shots_fts;
        CREATE VIRTUAL TABLE shots_fts USING fts5 (
            ocr_text, tags, notes, app, window_title, ai_description, ai_tags,
            tokenize = \"unicode61 remove_diacritics 2 categories 'L* N* Co Mn Mc'\"
        ); ",
        fts_split_row!("s.id")
    ),
    "INSERT INTO shots_fts (shots_fts, rank) VALUES ('secure-delete', 1);",
];

#[cfg(test)]
pub const AI_WAITING: i64 = 0;
#[cfg(test)]
pub const AI_DONE: i64 = 1;
#[cfg(test)]
pub const AI_FAILED: i64 = 2;
#[cfg(test)]
pub const AI_SKIPPED: i64 = 3;

#[derive(Debug)]
pub enum LibraryError {
    Sql(rusqlite::Error),
    Io(io::Error),
    Image(image::ImageError),
    NotFound(i64),
    NoPreview,
    NoThumbnail,
    OutOfDate,
    TooNew(i64),
    BadName(String),
    NameTaken(String),
    Unreachable(PathBuf),
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql(err) => write!(f, "library database error: {err}"),
            Self::Io(err) => write!(f, "{err}"),
            Self::Image(err) => write!(f, "could not read the capture: {err}"),
            Self::NotFound(id) => write!(f, "no capture with id {id} in the library"),
            Self::NoPreview => write!(
                f,
                "the recording's preview needs ffmpeg, which is not ready"
            ),
            Self::NoThumbnail => write!(f, "the edited capture has no thumbnail yet"),
            Self::OutOfDate => write!(f, "the capture was edited again while it was drawn"),
            Self::TooNew(version) => write!(
                f,
                "the library was created by a newer Grab-it (schema {version})"
            ),
            Self::BadName(why) => write!(f, "{why}"),
            Self::NameTaken(name) => write!(f, "There is already a file called {name}."),
            Self::Unreachable(path) => write!(
                f,
                "{} can't be reached. Connect its drive and try again.",
                path.display()
            ),
        }
    }
}

impl std::error::Error for LibraryError {}

impl From<rusqlite::Error> for LibraryError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sql(err)
    }
}

impl From<io::Error> for LibraryError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<image::ImageError> for LibraryError {
    fn from(err: image::ImageError) -> Self {
        Self::Image(err)
    }
}

pub type LibraryResult<T> = std::result::Result<T, LibraryError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Neighbour {
    Newer,
    Older,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ShotKind {
    #[default]
    Image,
    Video,
    Gif,
}

impl ShotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Gif => "gif",
        }
    }

    pub(crate) fn from_column(value: &str) -> Self {
        match value {
            "video" => Self::Video,
            "gif" => Self::Gif,
            _ => Self::Image,
        }
    }

    pub fn of_recording(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
        match ext.as_str() {
            "mp4" => Some(Self::Video),
            "gif" => Some(Self::Gif),
            _ => None,
        }
    }

    pub fn is_recording(self) -> bool {
        self != Self::Image
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Shot {
    pub id: i64,
    pub kind: ShotKind,
    pub path: PathBuf,
    pub file_name: String,
    pub thumb_path: PathBuf,
    pub captured_at: i64,
    pub mode: Option<String>,
    pub app: Option<String>,
    pub window_title: Option<String>,
    pub width: u32,
    pub height: u32,
    pub tags: Vec<String>,
    pub notes: String,
    pub ai_description: Option<String>,
    pub ai_category: Option<String>,
    pub ai_tags: Vec<String>,
    pub ai_waiting: bool,
    pub duration_ms: Option<u64>,
    pub bytes: Option<u64>,
    pub keep: bool,
    pub edited_at: Option<i64>,
    pub thumb_stale: bool,
}

pub(crate) const SHOT_COLUMNS: &str = "s.id, s.path, s.thumb_path, s.captured_at, s.mode, s.app, \
     s.window_title, s.width, s.height, s.notes, s.ai_description, s.ai_category, s.kind, \
     s.duration_ms, s.bytes, s.keep, s.ai_state";
pub(crate) const SHOT_COLUMN_COUNT: usize = 17;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum ShotText {
    Waiting,
    Read { text: String },
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShotPage {
    pub shots: Vec<Shot>,
    pub offset: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RescanReport {
    pub added: usize,
    pub removed: usize,
    pub refreshed: usize,
}

impl RescanReport {
    pub fn changed(self) -> bool {
        self.added > 0 || self.removed > 0 || self.refreshed > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiJob {
    pub id: i64,
    pub path: PathBuf,
    pub ocr_text: Option<String>,
    pub app: Option<String>,
    pub window_title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiDescription {
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AiCounts {
    pub done: u32,
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrJob {
    pub id: i64,
    pub path: PathBuf,
}

pub struct Library {
    conn: Connection,
    skips_found: bool,
}

impl Library {
    pub fn open(path: &Path) -> LibraryResult<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> LibraryResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> LibraryResult<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "secure_delete", true)?;
        Self::add_functions(&conn)?;
        let mut library = Self {
            conn,
            skips_found: false,
        };
        library.migrate()?;
        Ok(library)
    }

    fn add_functions(conn: &Connection) -> LibraryResult<()> {
        conn.create_scalar_function(
            "folded",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| Ok(context.get::<String>(0)?.to_lowercase()),
        )?;
        conn.create_scalar_function(
            "split_for_search",
            1,
            FunctionFlags::SQLITE_UTF8
                | FunctionFlags::SQLITE_DETERMINISTIC
                | FunctionFlags::SQLITE_INNOCUOUS,
            |context| Ok(split_for_search(&context.get::<String>(0)?)),
        )?;
        Ok(())
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.conn
    }

    pub fn schema_version(&self) -> LibraryResult<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    fn migrate(&mut self) -> LibraryResult<()> {
        let current = self.schema_version()?;
        let latest = MIGRATIONS.len() as i64;
        if current > latest {
            return Err(LibraryError::TooNew(current));
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", index as i64 + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn add_capture(&mut self, png: &Path) -> LibraryResult<Shot> {
        let prepared = prepare_capture(png)?;
        self.insert(&prepared)
    }

    pub fn insert(&mut self, shot: &PreparedShot) -> LibraryResult<Shot> {
        let tx = self.conn.transaction()?;
        forget_missing_at(&tx, &shot.path)?;
        let id = insert_prepared(&tx, shot)?;
        tx.commit()?;
        self.get(id)
    }

    #[cfg(test)]
    pub fn rescan(&mut self, save_folder: &Path) -> LibraryResult<RescanReport> {
        let known = self.known()?;
        let scan = scan_files(&known, save_folder, None)?;
        self.apply(&scan)
    }

    pub fn known(&self) -> LibraryResult<Vec<KnownShot>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {KNOWN_COLUMNS} FROM shots"))?;
        let known = stmt
            .query_map([], known_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(known)
    }

    fn known_images(&self, ids: &[i64]) -> LibraryResult<Vec<KnownShot>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {KNOWN_COLUMNS} FROM shots WHERE id = ?1 AND kind = 'image'"
        ))?;
        let mut known = Vec::new();
        for id in ids {
            known.extend(stmt.query_row([id], known_from_row).optional()?);
        }
        Ok(known)
    }

    pub fn has_old_contents(&self, id: i64) -> bool {
        self.known_images(&[id]).is_ok_and(|shots| {
            shots
                .iter()
                .any(|shot| matches!(new_contents(shot), Ok(Some(_))))
        })
    }

    pub fn apply(&mut self, scan: &ScanResult) -> LibraryResult<RescanReport> {
        let mut report = RescanReport::default();
        let tx = self.conn.transaction()?;
        for respelt in &scan.respelt {
            report.refreshed += usize::from(apply_respelt(&tx, respelt)?);
        }
        for (from, to) in &scan.twins {
            report.refreshed += usize::from(apply_twin(&tx, *from, *to)?);
        }
        let mut moved = HashSet::new();
        for (from, shot) in &scan.moved {
            if let Some(id) = insert_found(&tx, shot)? {
                take_over(&tx, *from, id)?;
                if self.skips_found {
                    skip_if_waiting(&tx, id)?;
                }
                moved.insert(*from);
                report.added += 1;
            }
        }
        let many_gone = scan.gone.len() > MANY_GONE && many_to_set_aside(&tx, &scan.gone)?;
        if many_gone {
            wipe_index_at_once(&tx, false)?;
        }
        let mut left_over = Vec::new();
        for (ids, gone) in [(&scan.gone, true), (&scan.unreachable, false)] {
            for id in ids {
                let row: Option<(String, bool, String)> = tx
                    .query_row(
                        "SELECT path, missing, thumb_path FROM shots WHERE id = ?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()?;
                let Some((path, missing, thumb)) = row else {
                    continue;
                };
                if Path::new(&path).is_file() {
                    continue;
                }
                if gone {
                    left_over.push(PathBuf::from(thumb));
                }
                if gone && !missing && moved.contains(id) {
                    tx.execute("DELETE FROM shots WHERE id = ?1", [id])?;
                } else if gone {
                    set_aside(&tx, *id)?;
                    forget_unmarked(&tx, *id)?;
                } else {
                    tx.execute("UPDATE shots SET missing = 1 WHERE id = ?1", [id])?;
                }
                report.removed += usize::from(!missing);
            }
        }
        if many_gone {
            tx.execute_batch("INSERT INTO shots_fts (shots_fts) VALUES ('optimize')")?;
            wipe_index_at_once(&tx, true)?;
        }
        report.added += bring_back(&tx, &scan.back, self.skips_found)?;
        for id in &scan.proven {
            tx.execute(
                "UPDATE shots SET mode = ?1 WHERE id = ?2 AND mode IS NULL",
                params![RECORDING_MODE, id],
            )?;
        }
        for shot in &scan.new {
            if let Some(id) = insert_found(&tx, shot)? {
                if self.skips_found {
                    skip_if_waiting(&tx, id)?;
                }
                report.added += 1;
            }
        }
        for shot in &scan.refreshed {
            let known: Option<i64> = tx
                .query_row(
                    "SELECT id FROM shots WHERE path = ?1",
                    [path_text(&shot.path)],
                    |row| row.get(0),
                )
                .optional()?;
            if known.is_some() && shot.path.is_file() {
                insert_prepared(&tx, shot)?;
                report.refreshed += 1;
            }
        }
        for changed in &scan.changed {
            report.refreshed += apply_changed(&tx, changed)?;
        }
        for (id, modified) in &scan.dated {
            tx.execute(
                "UPDATE shots SET modified_at = ?1 WHERE id = ?2",
                params![modified, id],
            )?;
        }
        let shared = separate_shared_thumbnails(&tx)?;
        report.refreshed += shared.len();
        let left_over = unused_thumbnails(&tx, left_over)?;
        tx.commit()?;
        for thumb in shared.into_iter().chain(left_over) {
            if let Err(err) = remove_if_present(&thumb) {
                eprintln!("Grab-it: could not delete {}: {err}", thumb.display());
            }
        }
        Ok(report)
    }

    pub fn count(&self) -> LibraryResult<u32> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM shots WHERE missing = 0", [], |row| {
                row.get(0)
            })?)
    }

    pub fn list(&self, offset: u32, limit: u32) -> LibraryResult<ShotPage> {
        let limit = limit.clamp(1, MAX_PAGE);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SHOT_COLUMNS} FROM shots s WHERE s.missing = 0
             ORDER BY s.captured_at DESC, s.id DESC LIMIT ?1 OFFSET ?2"
        ))?;
        let mut shots = stmt
            .query_map(params![limit, offset], shot_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        for shot in &mut shots {
            self.fill_tags(shot)?;
        }
        Ok(ShotPage {
            shots,
            offset,
            total: self.count()?,
        })
    }

    pub fn videos(&self) -> LibraryResult<Vec<Shot>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SHOT_COLUMNS} FROM shots s WHERE s.missing = 0 AND s.kind = 'video'
             ORDER BY s.captured_at DESC, s.id DESC"
        ))?;
        let shots = stmt.query_map([], shot_from_row)?;
        Ok(shots.collect::<Result<_, _>>()?)
    }

    pub fn id_for_path(&self, png: &Path) -> LibraryResult<Option<i64>> {
        let lookup = |path: &Path| {
            self.conn
                .query_row(
                    "SELECT id FROM shots WHERE path = ?1 AND missing = 0",
                    [path_text(path)],
                    |row| row.get(0),
                )
                .optional()
        };
        if let Some(id) = lookup(png)? {
            return Ok(Some(id));
        }
        let canonical = canonical(png);
        if canonical == png {
            return Ok(None);
        }
        Ok(lookup(&canonical)?)
    }

    pub fn get(&self, id: i64) -> LibraryResult<Shot> {
        let mut shot = self
            .conn
            .query_row(
                &format!("SELECT {SHOT_COLUMNS} FROM shots s WHERE s.id = ?1 AND s.missing = 0"),
                [id],
                shot_from_row,
            )
            .optional()?
            .ok_or(LibraryError::NotFound(id))?;
        self.fill_tags(&mut shot)?;
        Ok(shot)
    }

    pub(crate) fn fill_tags(&self, shot: &mut Shot) -> LibraryResult<()> {
        shot.tags = self.tags_in("shot_tags", shot.id)?;
        shot.ai_tags = self.tags_in("shot_ai_tags", shot.id)?;
        Ok(())
    }

    fn tags_in(&self, table: &str, id: i64) -> LibraryResult<Vec<String>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT tag FROM {table} WHERE shot_id = ?1 ORDER BY tag COLLATE NOCASE"
        ))?;
        let tags = stmt
            .query_map([id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(tags)
    }

    pub fn set_tags(&mut self, id: i64, tags: &[String]) -> LibraryResult<Shot> {
        let tags = normalize_tags(tags);
        let tx = self.conn.transaction()?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT id FROM shots WHERE id = ?1 AND missing = 0",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(LibraryError::NotFound(id));
        }
        tx.execute("DELETE FROM shot_tags WHERE shot_id = ?1", [id])?;
        for tag in &tags {
            tx.execute(
                "INSERT INTO shot_tags (shot_id, tag) VALUES (?1, ?2)",
                params![id, tag],
            )?;
        }
        tx.commit()?;
        self.get(id)
    }

    pub fn set_notes(&mut self, id: i64, notes: &str) -> LibraryResult<Shot> {
        let changed = self.conn.execute(
            "UPDATE shots SET notes = ?1 WHERE id = ?2 AND missing = 0",
            params![notes, id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        self.get(id)
    }

    pub fn set_keep(&mut self, id: i64, keep: bool) -> LibraryResult<Shot> {
        let changed = self.conn.execute(
            "UPDATE shots SET keep = ?1 WHERE id = ?2 AND missing = 0",
            params![keep, id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        self.get(id)
    }

    pub fn delete(&mut self, id: i64) -> LibraryResult<Shot> {
        let shot = self.get(id)?;
        remove_original(&shot.path)?;
        let extras = own_files(&shot);
        for extra in extras.iter().filter(|extra| !is_foreign(extra, &shot.path)) {
            if let Err(err) = remove_if_present(extra) {
                eprintln!("Grab-it: could not delete {}: {err}", extra.display());
            }
        }
        remove_assets(&shot.path);
        self.forget(id)?;
        Ok(shot)
    }

    pub(crate) fn forget(&mut self, id: i64) -> LibraryResult<()> {
        self.conn.execute("DELETE FROM shots WHERE id = ?1", [id])?;
        Ok(())
    }

    pub(crate) fn trashed(&mut self, id: i64) -> LibraryResult<()> {
        let tx = self.conn.transaction()?;
        set_aside(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    fn missing(&self) -> LibraryResult<Vec<(i64, PathBuf)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path FROM shots WHERE missing = 1")?;
        let missing = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
            })?
            .collect::<Result<_, _>>()?;
        Ok(missing)
    }

    pub fn rename(&mut self, id: i64, name: &str) -> LibraryResult<Shot> {
        let shot = self.get(id)?;
        let Some(target) = self.rename_target(&shot, name)? else {
            return Ok(shot);
        };
        let (assets_from, assets_to) = (
            capture::assets_dir(&shot.path),
            capture::assets_dir(&target.path),
        );
        let has_assets = assets_from.try_exists()?;
        let moves = sidecar_moves(&shot, &target);
        fs::rename(&shot.path, &target.path)?;
        if has_assets && let Err(err) = fs::rename(&assets_from, &assets_to) {
            fs::rename(&target.path, &shot.path)?;
            return Err(err.into());
        }
        for (from, to) in &moves {
            if from.exists()
                && let Err(err) = fs::rename(from, to)
            {
                eprintln!(
                    "Grab-it: could not rename {} to {}: {err}",
                    from.display(),
                    to.display()
                );
            }
        }
        let updated = self.move_row(id, &target);
        if let Err(err) = updated {
            if let Err(back) = fs::rename(&target.path, &shot.path) {
                eprintln!(
                    "Grab-it: could not rename {} back: {back}",
                    target.path.display()
                );
            }
            for (from, to) in &moves {
                if to.exists() {
                    let _ = fs::rename(to, from);
                }
            }
            if has_assets {
                let _ = fs::rename(&assets_to, &assets_from);
            }
            return Err(err);
        }
        if shot.kind == ShotKind::Video {
            crate::joins::rename_everywhere(&shot.path, &target.path);
        }
        self.get(id)
    }

    fn move_row(&mut self, id: i64, target: &Shot) -> LibraryResult<()> {
        let tx = self.conn.transaction()?;
        forget_missing_at(&tx, &target.path)?;
        tx.execute(
            "UPDATE shots SET path = ?1, thumb_path = ?2 WHERE id = ?3",
            params![path_text(&target.path), path_text(&target.thumb_path), id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn rename_target(&self, shot: &Shot, name: &str) -> LibraryResult<Option<Shot>> {
        let file_name = renamed_file_name(&shot.path, name)?;
        if file_name == shot.file_name {
            return Ok(None);
        }
        let target = moved_to(shot, shot.path.with_file_name(&file_name));
        if !names_fit(&target) {
            return Err(LibraryError::BadName("That name is too long.".into()));
        }
        if let Some(sibling) = sibling_recording(&target, Some(&shot.path)) {
            return Err(LibraryError::NameTaken(sibling));
        }
        if !self.is_free(&target, Some(shot))? {
            return Err(LibraryError::NameTaken(file_name));
        }
        Ok(Some(target))
    }

    pub fn copy_target(&self, shot: &Shot) -> LibraryResult<Shot> {
        let stem = shot
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let extension = shot
            .path
            .extension()
            .map(|ext| format!(".{}", ext.to_string_lossy()))
            .unwrap_or_default();
        for n in 1..=MAX_COPIES {
            let copy = if n == 1 {
                " copy".to_owned()
            } else {
                format!(" copy {n}")
            };
            let mut kept = stem.as_str();
            let target = loop {
                let name = format!("{}{copy}{extension}", kept.trim_end());
                let target = moved_to(shot, shot.path.with_file_name(name));
                let shorter = kept.char_indices().next_back().map_or(0, |(at, _)| at);
                if shorter == 0 || names_fit(&target) {
                    break target;
                }
                kept = &kept[..shorter];
            };
            if self.is_free(&target, None)? {
                return Ok(target);
            }
        }
        Err(LibraryError::NameTaken(format!(
            "{stem} copy {MAX_COPIES}{extension}"
        )))
    }

    fn is_free(&self, target: &Shot, current: Option<&Shot>) -> LibraryResult<bool> {
        let current_path = current.map(|shot| shot.path.as_path());
        if taken(&target.path, current_path) || sibling_recording(target, current_path).is_some() {
            return Ok(false);
        }
        if taken(
            &capture::assets_dir(&target.path),
            current
                .map(|shot| capture::assets_dir(&shot.path))
                .as_deref(),
        ) {
            return Ok(false);
        }
        let currents = current.map(extra_files);
        for (index, to) in extra_files(target).iter().enumerate() {
            if *to == target.thumb_path {
                continue;
            }
            let from = currents.as_ref().and_then(|files| files.get(index));
            if taken(to.as_path(), from.map(PathBuf::as_path)) {
                return Ok(false);
            }
        }
        let row: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM shots WHERE path = ?1 AND missing = 0",
                [path_text(&target.path)],
                |row| row.get(0),
            )
            .optional()?;
        Ok(row.is_none_or(|row| current.is_some_and(|shot| shot.id == row)))
    }

    #[cfg(test)]
    pub fn next_for_ocr(&self) -> LibraryResult<Option<OcrJob>> {
        self.next_for_ocr_except(&[])
    }

    pub fn next_for_ocr_except(&self, away: &[i64]) -> LibraryResult<Option<OcrJob>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, path FROM shots WHERE missing = 0 AND ocr_state = 0 AND kind = 'image'
                 AND id NOT IN (SELECT value FROM json_each(?1))
                 ORDER BY captured_at DESC, id DESC LIMIT 1",
                [serde_json::json!(away).to_string()],
                |row| {
                    Ok(OcrJob {
                        id: row.get(0)?,
                        path: PathBuf::from(row.get::<_, String>(1)?),
                    })
                },
            )
            .optional()?)
    }

    pub fn neighbour_image(
        &self,
        path: &Path,
        direction: Neighbour,
    ) -> LibraryResult<Option<PathBuf>> {
        let Some(id) = self.id_for_path(path)? else {
            return Ok(None);
        };
        let captured_at: i64 =
            self.conn
                .query_row("SELECT captured_at FROM shots WHERE id = ?1", [id], |row| {
                    row.get(0)
                })?;
        let sql = match direction {
            Neighbour::Newer => {
                "SELECT path FROM shots WHERE missing = 0 AND kind = 'image'
                 AND (captured_at > ?1 OR (captured_at = ?1 AND id > ?2))
                 ORDER BY captured_at ASC, id ASC LIMIT 1"
            }
            Neighbour::Older => {
                "SELECT path FROM shots WHERE missing = 0 AND kind = 'image'
                 AND (captured_at < ?1 OR (captured_at = ?1 AND id < ?2))
                 ORDER BY captured_at DESC, id DESC LIMIT 1"
            }
        };
        Ok(self
            .conn
            .query_row(sql, params![captured_at, id], |row| row.get::<_, String>(0))
            .optional()?
            .map(PathBuf::from))
    }

    fn image_paths(&self) -> LibraryResult<Vec<PathBuf>> {
        let mut stmt = self.conn.prepare(
            "SELECT path FROM shots WHERE missing = 0 AND kind = 'image'
             ORDER BY captured_at DESC, id DESC",
        )?;
        let paths = stmt
            .query_map([], |row| row.get::<_, String>(0).map(PathBuf::from))?
            .collect::<Result<_, _>>()?;
        Ok(paths)
    }

    pub fn pending_ocr_count(&self) -> LibraryResult<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM shots WHERE missing = 0 AND ocr_state = 0 AND kind = 'image'",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn set_ocr_text(&mut self, id: i64, text: &str) -> LibraryResult<()> {
        let changed = self.conn.execute(
            "UPDATE shots SET ocr_text = ?1, ocr_state = 1 WHERE id = ?2 AND missing = 0",
            params![text, id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        Ok(())
    }

    pub fn set_ocr_lines(&mut self, id: i64, lines: &[OcrLine]) -> LibraryResult<()> {
        let words =
            serde_json::to_string(lines).map_err(|err| LibraryError::Io(io::Error::other(err)))?;
        let changed = self.conn.execute(
            "UPDATE shots SET ocr_text = ?1, ocr_words = ?2, ocr_state = 1 WHERE id = ?3 AND missing = 0",
            params![crate::ocr::lines_text(lines), words, id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        Ok(())
    }

    pub fn lines(&self, id: i64) -> LibraryResult<Option<Vec<OcrLine>>> {
        let words = self
            .conn
            .query_row(
                "SELECT CASE WHEN ocr_state = 1 AND kind = 'image' THEN ocr_words END
                 FROM shots WHERE id = ?1",
                [id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .ok_or(LibraryError::NotFound(id))?;
        let Some(words) = words else {
            return Ok(None);
        };
        match serde_json::from_str(&words) {
            Ok(lines) => Ok(Some(lines)),
            Err(err) => {
                eprintln!("Grab-it: the word boxes of shot {id} are unreadable: {err}");
                Ok(None)
            }
        }
    }

    pub fn text(&self, id: i64) -> LibraryResult<ShotText> {
        let (state, text) = self
            .conn
            .query_row(
                "SELECT ocr_state, ocr_text FROM shots WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .ok_or(LibraryError::NotFound(id))?;
        Ok(match state {
            0 => ShotText::Waiting,
            1 => ShotText::Read {
                text: text.unwrap_or_default(),
            },
            _ => ShotText::Failed,
        })
    }

    pub fn mark_ocr_failed(&mut self, id: i64) -> LibraryResult<()> {
        self.conn.execute(
            "UPDATE shots SET ocr_state = 2 WHERE id = ?1 AND missing = 0",
            [id],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub fn next_for_ai(&self) -> LibraryResult<Option<AiJob>> {
        self.next_for_ai_except(&[])
    }

    pub fn next_for_ai_except(&self, away: &[i64]) -> LibraryResult<Option<AiJob>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, path, CASE WHEN ocr_state = 1 THEN ocr_text END, app, window_title
                 FROM shots WHERE missing = 0 AND ai_state = 0 AND ocr_state <> 0 AND kind = 'image'
                 AND id NOT IN (SELECT value FROM json_each(?1))
                 ORDER BY captured_at DESC, id DESC LIMIT 1",
                [serde_json::json!(away).to_string()],
                |row| {
                    Ok(AiJob {
                        id: row.get(0)?,
                        path: PathBuf::from(row.get::<_, String>(1)?),
                        ocr_text: row.get(2)?,
                        app: row.get(3)?,
                        window_title: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn ai_capture_count(&self, waiting: bool) -> LibraryResult<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM shots WHERE missing = 0 AND kind = 'image' AND (?1 = 0 OR ai_state = 0)",
            [waiting],
            |row| row.get(0),
        )?)
    }

    pub fn ai_counts(&self) -> LibraryResult<AiCounts> {
        Ok(self.conn.query_row(
            "SELECT coalesce(sum(ai_state IN (1, 2)), 0), coalesce(sum(ai_state <> 3), 0)
             FROM shots WHERE missing = 0 AND kind = 'image'",
            [],
            |row| {
                Ok(AiCounts {
                    done: row.get(0)?,
                    total: row.get(1)?,
                })
            },
        )?)
    }

    #[cfg(test)]
    pub fn ai_state(&self, id: i64) -> LibraryResult<i64> {
        self.conn
            .query_row("SELECT ai_state FROM shots WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(LibraryError::NotFound(id))
    }

    #[cfg(test)]
    pub fn ai_model(&self, id: i64) -> LibraryResult<Option<String>> {
        self.conn
            .query_row("SELECT ai_model FROM shots WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(LibraryError::NotFound(id))
    }

    pub fn set_ai_description(
        &mut self,
        id: i64,
        description: &AiDescription,
        model: &str,
    ) -> LibraryResult<()> {
        let tags = normalize_tags(&description.tags);
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE shots SET ai_description = ?1, ai_category = ?2, ai_model = ?3, ai_state = 1
             WHERE id = ?4 AND missing = 0",
            params![description.description, description.category, model, id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        tx.execute("DELETE FROM shot_ai_tags WHERE shot_id = ?1", [id])?;
        for tag in &tags {
            tx.execute(
                "INSERT INTO shot_ai_tags (shot_id, tag) VALUES (?1, ?2)",
                params![id, tag],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_ai_tag(&mut self, id: i64, tag: &str) -> LibraryResult<Shot> {
        self.conn.execute(
            "DELETE FROM shot_ai_tags WHERE shot_id = ?1 AND folded(tag) = folded(?2)",
            params![id, tag],
        )?;
        self.get(id)
    }

    pub fn mark_ai_failed(&mut self, id: i64) -> LibraryResult<()> {
        let changed = self.conn.execute(
            "UPDATE shots SET ai_state = 2 WHERE id = ?1 AND missing = 0",
            [id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        Ok(())
    }

    pub fn requeue_ai(&mut self, id: i64) -> LibraryResult<()> {
        let changed = self.conn.execute(
            "UPDATE shots SET ai_state = 0 WHERE id = ?1 AND kind = 'image'",
            [id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        Ok(())
    }

    pub fn requeue_all_ai(&mut self) -> LibraryResult<usize> {
        Ok(self.conn.execute(
            "UPDATE shots SET ai_state = 0 WHERE ai_state <> 0 AND kind = 'image'",
            [],
        )?)
    }

    pub fn ai_waiting(&self, id: i64) -> LibraryResult<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM shots WHERE id = ?1 AND missing = 0 AND ai_state = 0 AND kind = 'image'",
                [id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn cancel_waiting_ai(&mut self) -> LibraryResult<usize> {
        Ok(self.conn.execute(
            "UPDATE shots SET ai_state = CASE WHEN ai_description IS NULL THEN 3 ELSE 1 END
             WHERE ai_state = 0 AND kind = 'image'",
            [],
        )?)
    }

    pub fn clear_ai(&mut self, id: i64) -> LibraryResult<()> {
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE shots SET ai_description = NULL, ai_category = NULL, ai_model = NULL,
                    ai_state = 3
             WHERE id = ?1",
            [id],
        )?;
        if changed == 0 {
            return Err(LibraryError::NotFound(id));
        }
        tx.execute("DELETE FROM shot_ai_tags WHERE shot_id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn skip_found(&mut self, skip: bool) {
        self.skips_found = skip;
    }

    pub fn skip_waiting_ai(&mut self) -> LibraryResult<usize> {
        Ok(self
            .conn
            .execute("UPDATE shots SET ai_state = 3 WHERE ai_state = 0", [])?)
    }

    #[cfg(test)]
    pub fn ocr_text(&self, id: i64) -> LibraryResult<Option<String>> {
        self.conn
            .query_row("SELECT ocr_text FROM shots WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(LibraryError::NotFound(id))
    }

    #[cfg(test)]
    pub fn thumbnail(&self, id: i64) -> LibraryResult<Vec<u8>> {
        thumbnail_bytes(&self.get(id)?, None)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownShot {
    pub id: i64,
    pub path: PathBuf,
    pub thumb_path: PathBuf,
    pub kind: ShotKind,
    pub has_duration: bool,
    pub bytes: Option<i64>,
    pub missing: bool,
    pub modified_at: Option<i64>,
    pub captured_at: i64,
    pub has_mode: bool,
    pub width: u32,
    pub height: u32,
}

const KNOWN_COLUMNS: &str = "id, path, thumb_path, kind, duration_ms IS NOT NULL, bytes, missing, \
     modified_at, captured_at, mode IS NOT NULL, width, height";

fn known_from_row(row: &Row<'_>) -> rusqlite::Result<KnownShot> {
    Ok(KnownShot {
        id: row.get(0)?,
        path: PathBuf::from(row.get::<_, String>(1)?),
        thumb_path: PathBuf::from(row.get::<_, String>(2)?),
        kind: ShotKind::from_column(&row.get::<_, String>(3)?),
        has_duration: row.get(4)?,
        bytes: row.get(5)?,
        missing: row.get(6)?,
        modified_at: row.get(7)?,
        captured_at: row.get(8)?,
        has_mode: row.get(9)?,
        width: row.get(10)?,
        height: row.get(11)?,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub id: i64,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub bytes: i64,
    pub modified_at: i64,
    pub resized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedShot {
    pub kind: ShotKind,
    pub path: PathBuf,
    pub thumb_path: PathBuf,
    pub captured_at: i64,
    pub mode: Option<String>,
    pub app: Option<String>,
    pub window_title: Option<String>,
    pub width: u32,
    pub height: u32,
    pub duration_ms: Option<u64>,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Respelt {
    pub id: i64,
    pub from: PathBuf,
    pub to: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanResult {
    pub respelt: Vec<Respelt>,
    pub twins: Vec<(i64, i64)>,
    pub moved: Vec<(i64, PreparedShot)>,
    pub proven: Vec<i64>,
    pub gone: Vec<i64>,
    pub unreachable: Vec<i64>,
    pub back: Vec<i64>,
    pub new: Vec<PreparedShot>,
    pub refreshed: Vec<PreparedShot>,
    pub changed: Vec<ChangedFile>,
    pub dated: Vec<(i64, i64)>,
}

fn build_prepared_shot(
    path: PathBuf,
    thumb_path: PathBuf,
    meta: Option<&CaptureMeta>,
    (width, height): (u32, u32),
    bytes: Option<u64>,
) -> PreparedShot {
    let captured_at = meta
        .and_then(|meta| DateTime::parse_from_rfc3339(&meta.captured_at).ok())
        .map(|time| time.timestamp_millis())
        .unwrap_or_else(|| modified_millis(&path));
    let mode = meta.and_then(|meta| {
        serde_json::to_value(meta.mode)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
    });
    let (app, window_title) = meta
        .map(|meta| (meta.app.clone(), meta.window_title.clone()))
        .unwrap_or_default();
    PreparedShot {
        kind: ShotKind::Image,
        path,
        thumb_path,
        captured_at,
        mode,
        app,
        window_title,
        width,
        height,
        duration_ms: None,
        bytes,
    }
}

pub(crate) fn prepare_capture_from_image(
    png: &Path,
    image: &image::RgbaImage,
    meta: &CaptureMeta,
    bytes: u64,
) -> LibraryResult<PreparedShot> {
    let path = canonical(png);
    let thumb_path = thumb_path(&path);
    if !is_edited(&path) {
        let saved = encode_thumbnail_rgba(image)
            .and_then(|png| write_thumb_atomic(&thumb_path, &png).map_err(LibraryError::from));
        log_unsaved(&thumb_path, saved);
    }
    let dimensions = if meta.width > 0 && meta.height > 0 {
        (meta.width, meta.height)
    } else {
        image.dimensions()
    };
    Ok(build_prepared_shot(
        path,
        thumb_path,
        Some(meta),
        dimensions,
        Some(bytes),
    ))
}

pub fn prepare_capture(png: &Path) -> LibraryResult<PreparedShot> {
    let path = canonical(png);
    let thumb_path = thumb_path(&path);
    if !is_edited(&path) && !is_drawn_since(&path, &thumb_path) {
        let image = crate::picture::open(&path)?;
        log_unsaved(&thumb_path, make_thumbnail(&path, &image, &thumb_path));
    }
    let meta = read_meta(&path);
    let dimensions = match (crate::picture::dimensions(&path), &meta) {
        (Ok(size), _) => size,
        (Err(_), Some(meta)) if meta.width > 0 && meta.height > 0 => (meta.width, meta.height),
        (Err(err), _) => return Err(err.into()),
    };
    let bytes = fs::metadata(&path).map(|meta| meta.len()).ok();
    Ok(build_prepared_shot(
        path,
        thumb_path,
        meta.as_ref(),
        dimensions,
        bytes,
    ))
}

pub fn prepare_recording(
    video: &Path,
    duration_ms: Option<u64>,
    ffmpeg: Option<&Path>,
) -> LibraryResult<PreparedShot> {
    let path = canonical(video);
    let kind = ShotKind::of_recording(&path).ok_or_else(|| {
        LibraryError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a recording", path.display()),
        ))
    })?;
    let meta = fs::metadata(&path)?;
    let probe = ffmpeg
        .map(|ffmpeg| crate::ffmpeg::probe_file(ffmpeg, &path))
        .unwrap_or_default();
    let size = probe.size.or_else(|| {
        (kind == ShotKind::Gif)
            .then(|| crate::picture::dimensions(&path).ok())
            .flatten()
    });
    let (width, height) = size.unwrap_or((0, 0));
    Ok(PreparedShot {
        kind,
        thumb_path: thumb_path(&path),
        captured_at: modified_millis(&path),
        mode: made_by_grab_it(&path, kind).then(|| RECORDING_MODE.to_owned()),
        app: None,
        window_title: None,
        width,
        height,
        duration_ms: duration_ms.or(probe.duration_ms),
        bytes: Some(meta.len()),
        path,
    })
}

pub const RECORDING_MODE: &str = "recording";
pub const UNCLEAR_MODE: &str = "unclear";

fn made_by_grab_it(recording: &Path, kind: ShotKind) -> bool {
    let stem = recording.file_stem().unwrap_or_default().to_string_lossy();
    match kind {
        ShotKind::Image => false,
        ShotKind::Gif => crate::media::is_own_gif_name(&stem),
        ShotKind::Video => {
            crate::record::cursor_path(recording).is_file()
                || crate::media::is_own_video_name(&stem)
        }
    }
}

#[cfg(any(test, feature = "bench"))]
pub fn scan_files(
    known: &[KnownShot],
    save_folder: &Path,
    ffmpeg: Option<&Path>,
) -> LibraryResult<ScanResult> {
    scan_files_telling(known, save_folder, ffmpeg, &mut |_| {})
}

fn scan_files_telling(
    known: &[KnownShot],
    save_folder: &Path,
    ffmpeg: Option<&Path>,
    certainly_new: &mut dyn FnMut(&PreparedShot),
) -> LibraryResult<ScanResult> {
    let mut scan = ScanResult::default();
    let pictures = media_in(&save_folder.join(ORIGINALS_DIR), |path| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    })?;
    let recordings = media_in(&save_folder.join(RECORDINGS_DIR), |path| {
        ShotKind::of_recording(path).is_some()
            && !is_unfinished(path)
            && path.metadata().is_ok_and(|metadata| metadata.len() > 0)
    })?;
    let mut on_disk: Vec<(PathBuf, bool)> = pictures
        .iter()
        .map(|path| (canonical(path), false))
        .chain(recordings.iter().map(|path| (canonical(path), true)))
        .collect();
    let linked = settle_links(known, &mut on_disk);
    let known = settle_spelling(known, &on_disk, &linked, &mut scan);
    let mut lost = Vec::new();
    for shot in &known {
        let present = shot.path.is_file();
        if shot.missing && present {
            scan.back.push(shot.id);
        }
        if present
            && shot.kind.is_recording()
            && !shot.has_mode
            && made_by_grab_it(&shot.path, shot.kind)
        {
            scan.proven.push(shot.id);
        }
        if present && shot.kind.is_recording() {
            let wants_duration = !shot.has_duration && ffmpeg.is_some();
            if wants_duration || shot.bytes.is_none() {
                match prepare_recording(&shot.path, None, ffmpeg) {
                    Ok(prepared) if prepared.duration_ms.is_some() || shot.bytes.is_none() => {
                        scan.refreshed.push(prepared);
                    }
                    Ok(_) => {}
                    Err(err) => eprintln!("Grab-it: skipped {}: {err}", shot.path.display()),
                }
            }
        } else if present && shot.bytes.is_none() {
            match prepare_capture(&shot.path) {
                Ok(prepared) => scan.refreshed.push(prepared),
                Err(err) => eprintln!("Grab-it: skipped {}: {err}", shot.path.display()),
            }
        } else if present {
            match changed_file(shot) {
                Ok(Some(changed)) => scan.changed.push(changed),
                Ok(None) => {
                    if let (None, Some(modified)) = (shot.modified_at, modified_at(&shot.path)) {
                        scan.dated.push((shot.id, modified));
                    }
                }
                Err(err) => eprintln!("Grab-it: skipped {}: {err}", shot.path.display()),
            }
            if !is_edited(&shot.path)
                && let Err(err) = ensure_thumbnail(&shot.path, &shot.thumb_path)
            {
                eprintln!(
                    "Grab-it: could not make a thumbnail for {}: {err}",
                    shot.path.display()
                );
            }
        } else {
            lost.push(shot);
            if is_gone(&shot.path) {
                scan.gone.push(shot.id);
            } else if !shot.missing {
                scan.unreachable.push(shot.id);
            }
        }
    }
    let paths: HashSet<&Path> = known.iter().map(|shot| shot.path.as_path()).collect();
    let lost_sizes: HashSet<i64> = lost.iter().filter_map(|row| row.bytes).collect();
    let mut found = Vec::new();
    for (path, is_recording) in &on_disk {
        if paths.contains(path.as_path()) {
            continue;
        }
        let prepared = if *is_recording {
            prepare_recording(path, None, ffmpeg)
        } else {
            prepare_capture(path)
        };
        match prepared {
            Ok(shot) => {
                if shot
                    .bytes
                    .is_none_or(|bytes| !lost_sizes.contains(&(bytes as i64)))
                {
                    certainly_new(&shot);
                }
                found.push(shot);
            }
            Err(err) => eprintln!("Grab-it: skipped {}: {err}", path.display()),
        }
    }
    let origins = find_origins(&found, &lost);
    for (shot, origin) in found.into_iter().zip(origins) {
        match origin {
            Origin::Row(id) => scan.moved.push((id, shot)),
            Origin::New => scan.new.push(shot),
            Origin::Unclear => scan.new.push(PreparedShot {
                mode: Some(UNCLEAR_MODE.to_owned()),
                ..shot
            }),
        }
    }
    Ok(scan)
}

fn folded_path(path: &Path) -> String {
    path.to_string_lossy()
        .nfc()
        .flat_map(char::to_lowercase)
        .nfc()
        .collect()
}

fn respelt_path(
    path: &Path,
    on_disk: &[(PathBuf, bool)],
    folded: &mut Option<HashMap<String, usize>>,
) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() && !meta.is_symlink() {
        return None;
    }
    let real = canonical(path);
    if real != path {
        return Some(real);
    }
    let folded = folded.get_or_insert_with(|| {
        on_disk
            .iter()
            .enumerate()
            .map(|(index, (path, _))| (folded_path(path), index))
            .collect()
    });
    let (listed, _) = &on_disk[*folded.get(&folded_path(path))?];
    (is_link(listed) == meta.is_symlink() && same_file(path, listed)).then(|| listed.clone())
}

pub(crate) fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink())
}

fn is_own_capture(shot: &KnownShot) -> bool {
    shot.has_mode
        && media_root(&shot.path)
            .file_name()
            .is_some_and(|name| name == ORIGINALS_DIR || name == RECORDINGS_DIR)
}

fn settle_links(
    known: &[KnownShot],
    on_disk: &mut Vec<(PathBuf, bool)>,
) -> HashMap<PathBuf, PathBuf> {
    let targets: HashMap<PathBuf, PathBuf> = on_disk
        .iter()
        .filter(|(path, _)| is_link(path))
        .filter_map(|(path, _)| Some((path.clone(), fs::canonicalize(path).ok()?)))
        .collect();
    if targets.is_empty() {
        return HashMap::new();
    }
    let rows: HashMap<&Path, &KnownShot> = known
        .iter()
        .map(|shot| (shot.path.as_path(), shot))
        .collect();
    let mut listed: HashSet<PathBuf> = on_disk
        .iter()
        .filter(|(path, _)| !targets.contains_key(path))
        .map(|(path, _)| path.clone())
        .collect();
    listed.extend(
        known
            .iter()
            .filter(|shot| is_own_capture(shot))
            .map(|shot| shot.path.clone()),
    );
    on_disk.retain(|(path, _)| {
        rows.contains_key(path.as_path())
            || targets
                .get(path)
                .is_none_or(|target| !listed.contains(target))
    });
    let mut linked = HashMap::new();
    on_disk.retain(|(path, _)| {
        let Some(target) = targets
            .get(path)
            .filter(|target| !listed.contains(*target) && !linked.contains_key(*target))
        else {
            return true;
        };
        let Some(shot) = rows.get(target.as_path()) else {
            return true;
        };
        match copy_edits(target, path, shot.kind) {
            Ok(()) => {
                linked.insert(target.clone(), path.clone());
                true
            }
            Err(err) => {
                eprintln!(
                    "Grab-it: could not copy the edits of {} to {}: {err}",
                    target.display(),
                    path.display()
                );
                false
            }
        }
    });
    linked
}

fn copy_edits(from: &Path, to: &Path, kind: ShotKind) -> LibraryResult<()> {
    let assets = capture::assets_dir(to);
    if !assets.exists() {
        copy_assets(&capture::assets_dir(from), &assets)?;
    }
    let thumb = thumb_path(from);
    let sidecars = companion_files(from, kind, &thumb)
        .into_iter()
        .zip(companion_files(to, kind, &thumb_path(to)))
        .filter(|(sidecar, copy)| *sidecar != thumb && sidecar.is_file() && !copy.exists());
    for (sidecar, copy) in sidecars {
        copy_new(&sidecar, &copy)?;
    }
    if kind == ShotKind::Video {
        crate::joins::rename_in(to, from, to);
    }
    Ok(())
}

fn settle_spelling(
    known: &[KnownShot],
    on_disk: &[(PathBuf, bool)],
    linked: &HashMap<PathBuf, PathBuf>,
    scan: &mut ScanResult,
) -> Vec<KnownShot> {
    let listed: HashSet<&Path> = on_disk.iter().map(|(path, _)| path.as_path()).collect();
    let mut folded = None;
    let mut wrong: Vec<(&KnownShot, PathBuf)> = known
        .iter()
        .filter(|shot| !listed.contains(shot.path.as_path()))
        .filter_map(|shot| {
            let real = match linked.get(&shot.path) {
                Some(link) => link.clone(),
                None => respelt_path(&shot.path, on_disk, &mut folded)?,
            };
            Some((shot, real))
        })
        .collect();
    if wrong.is_empty() {
        return known.to_vec();
    }
    wrong.sort_by_key(|(shot, _)| shot.missing);
    let mut holders: HashMap<PathBuf, &KnownShot> =
        known.iter().map(|shot| (shot.path.clone(), shot)).collect();
    let mut dropped = HashSet::new();
    let mut moved = HashMap::new();
    for (shot, real) in wrong {
        match holders.get(&real) {
            Some(holder) if !holder.missing => {
                if !shot.missing {
                    scan.twins.push((shot.id, holder.id));
                }
                dropped.insert(shot.id);
            }
            Some(_) if shot.missing => {
                dropped.insert(shot.id);
            }
            holder => {
                dropped.extend(holder.map(|holder| holder.id));
                scan.respelt.push(Respelt {
                    id: shot.id,
                    from: shot.path.clone(),
                    to: real.clone(),
                });
                moved.insert(shot.id, real.clone());
                holders.insert(real, shot);
            }
        }
    }
    known
        .iter()
        .filter(|shot| !dropped.contains(&shot.id))
        .map(|shot| match moved.remove(&shot.id) {
            Some(path) => KnownShot {
                thumb_path: thumb_path(&path),
                path,
                ..shot.clone()
            },
            None => shot.clone(),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    New,
    Row(i64),
    Unclear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Likeness {
    Different,
    Unsure,
    Same,
}

const COARSE_CLOCK_MS: u64 = 2_000;

fn likeness(row: &KnownShot, file: &PreparedShot) -> Likeness {
    let sizes_known = row.width > 0 && file.width > 0;
    if row.kind != file.kind
        || row.bytes.is_none()
        || row.bytes != file.bytes.map(|bytes| bytes as i64)
        || (sizes_known && (row.width, row.height) != (file.width, file.height))
    {
        return Likeness::Different;
    }
    if row.kind == ShotKind::Image && row.has_mode && file.mode.is_some() {
        return if row.captured_at == file.captured_at {
            Likeness::Same
        } else {
            Likeness::Different
        };
    }
    let same_name = row.path.file_name() == file.path.file_name();
    let was = row
        .modified_at
        .or(row.kind.is_recording().then_some(row.captured_at));
    let (Some(was), Some(now)) = (was, modified_at(&file.path)) else {
        return Likeness::Unsure;
    };
    let whole_second = now % 1_000 == 0;
    if (was == now && !whole_second) || (same_name && was.abs_diff(now) <= COARSE_CLOCK_MS) {
        Likeness::Same
    } else if was == now || same_name {
        Likeness::Unsure
    } else {
        Likeness::Different
    }
}

fn find_origin(file: &PreparedShot, lost: &[&KnownShot]) -> Origin {
    let mut same = Vec::new();
    let mut unsure = false;
    for row in lost {
        match likeness(row, file) {
            Likeness::Same => same.push(*row),
            Likeness::Unsure => unsure = true,
            Likeness::Different => {}
        }
    }
    if same.iter().any(|row| !row.missing) {
        same.retain(|row| !row.missing);
    }
    let named = |row: &&KnownShot| row.path.file_name() == file.path.file_name();
    if same.iter().any(named) {
        same.retain(named);
        return same
            .iter()
            .map(|row| row.id)
            .max()
            .map_or(Origin::New, Origin::Row);
    }
    match same.as_slice() {
        [row] => Origin::Row(row.id),
        [] if !unsure => Origin::New,
        _ => Origin::Unclear,
    }
}

fn find_origins(files: &[PreparedShot], lost: &[&KnownShot]) -> Vec<Origin> {
    let mut by_size: HashMap<i64, Vec<&KnownShot>> = HashMap::new();
    for row in lost {
        if let Some(bytes) = row.bytes {
            by_size.entry(bytes).or_default().push(row);
        }
    }
    let mut origins: Vec<Origin> = files
        .iter()
        .map(|file| {
            file.bytes
                .and_then(|bytes| by_size.get(&(bytes as i64)))
                .map_or(Origin::New, |rows| find_origin(file, rows))
        })
        .collect();
    let mut claims: HashMap<i64, Vec<usize>> = HashMap::new();
    for (index, origin) in origins.iter().enumerate() {
        if let Origin::Row(id) = origin {
            claims.entry(*id).or_default().push(index);
        }
    }
    for (id, files_of_row) in claims.into_iter().filter(|(_, files)| files.len() > 1) {
        let name = lost
            .iter()
            .find(|row| row.id == id)
            .and_then(|row| row.path.file_name());
        let named: Vec<usize> = files_of_row
            .iter()
            .copied()
            .filter(|index| files[*index].path.file_name() == name)
            .collect();
        for index in files_of_row {
            if named != [index] {
                origins[index] = Origin::Unclear;
            }
        }
    }
    origins
}

struct NewContents {
    bytes: i64,
    modified: i64,
    resized: bool,
}

fn new_contents(shot: &KnownShot) -> LibraryResult<Option<NewContents>> {
    let bytes = fs::metadata(&shot.path)?.len() as i64;
    let Some(modified) = modified_at(&shot.path) else {
        return Ok(None);
    };
    let resized = shot.bytes.is_some_and(|known| known != bytes);
    let same = !resized && shot.modified_at.is_none_or(|known| known == modified);
    Ok((!same).then_some(NewContents {
        bytes,
        modified,
        resized,
    }))
}

fn changed_file(shot: &KnownShot) -> LibraryResult<Option<ChangedFile>> {
    let Some(NewContents {
        bytes,
        modified,
        resized,
    }) = new_contents(shot)?
    else {
        return Ok(None);
    };
    let image = crate::picture::open(&shot.path)?;
    if is_edited(&shot.path) {
        remove_if_present(&shot.thumb_path)?;
    } else {
        make_thumbnail(&shot.path, &image, &shot.thumb_path)?;
    }
    Ok(Some(ChangedFile {
        id: shot.id,
        path: shot.path.clone(),
        width: image.width(),
        height: image.height(),
        bytes,
        modified_at: modified,
        resized,
    }))
}

fn apply_changed(conn: &Connection, changed: &ChangedFile) -> LibraryResult<usize> {
    Ok(conn.execute(
        "UPDATE shots SET width = ?1, height = ?2, bytes = ?3, modified_at = ?4,
                ocr_text = CASE WHEN ?5 THEN NULL ELSE ocr_text END,
                ocr_words = NULL, ocr_state = 0,
                ai_state = CASE WHEN ?5 AND ai_state <> 3 THEN 0 ELSE ai_state END
         WHERE id = ?6 AND path = ?7",
        params![
            changed.width,
            changed.height,
            changed.bytes,
            changed.modified_at,
            changed.resized,
            changed.id,
            path_text(&changed.path),
        ],
    )?)
}

fn is_gone(path: &Path) -> bool {
    media_root(path).is_dir()
        && fs::symlink_metadata(path).is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
}

fn wipe_index_at_once(conn: &Connection, at_once: bool) -> LibraryResult<()> {
    conn.execute(
        "INSERT INTO shots_fts (shots_fts, rank) VALUES ('secure-delete', ?1)",
        [at_once],
    )?;
    Ok(())
}

const TO_SET_ASIDE: &str = "(missing = 0 OR ocr_words IS NOT NULL OR ai_description IS NOT NULL
    OR ai_category IS NOT NULL OR ai_model IS NOT NULL
    OR (kind = 'image' AND (ocr_text IS NOT NULL OR ocr_state <> 0))
    OR ai_state NOT IN (0, 3))";

fn many_to_set_aside(conn: &Connection, ids: &[i64]) -> LibraryResult<bool> {
    let mut stmt = conn.prepare(&format!(
        "SELECT 1 FROM shots WHERE id = ?1 AND {TO_SET_ASIDE}"
    ))?;
    let mut count = 0;
    for id in ids {
        count += usize::from(stmt.exists([id])?);
    }
    Ok(count > MANY_GONE)
}

fn set_aside(conn: &Connection, id: i64) -> LibraryResult<()> {
    conn.execute("DELETE FROM shot_ai_tags WHERE shot_id = ?1", [id])?;
    conn.execute(
        &format!(
            "UPDATE shots SET missing = 1, ocr_words = NULL,
                ocr_text = CASE WHEN kind = 'image' THEN NULL ELSE ocr_text END,
                ocr_state = CASE WHEN kind = 'image' THEN 0 ELSE ocr_state END,
                ai_description = NULL, ai_category = NULL, ai_model = NULL,
                ai_state = CASE WHEN ai_state = 3 THEN 3 ELSE 0 END
         WHERE id = ?1 AND {TO_SET_ASIDE}"
        ),
        [id],
    )?;
    Ok(())
}

fn forget_unmarked(conn: &Connection, id: i64) -> LibraryResult<()> {
    conn.execute(
        "DELETE FROM shots WHERE id = ?1 AND keep = 0 AND trim(notes) = ''
         AND NOT EXISTS (SELECT 1 FROM shot_tags t WHERE t.shot_id = shots.id)",
        [id],
    )?;
    Ok(())
}

fn forget_missing_at(conn: &Connection, path: &Path) -> LibraryResult<()> {
    for id in rows_at(conn, path)? {
        conn.execute("DELETE FROM shots WHERE id = ?1 AND missing = 1", [id])?;
    }
    Ok(())
}

fn rows_at(conn: &Connection, path: &Path) -> LibraryResult<Vec<i64>> {
    let mut rows: Vec<i64> = conn
        .query_row(
            "SELECT id FROM shots WHERE path = ?1",
            [path_text(path)],
            |row| row.get(0),
        )
        .optional()?
        .into_iter()
        .collect();
    rows.extend(
        other_spellings(conn, &[path])?
            .iter()
            .filter(|other| same_file(&other.path, path))
            .map(|other| other.id),
    );
    Ok(rows)
}

struct OtherSpelling {
    of: usize,
    id: i64,
    path: PathBuf,
}

const FILE_TIME_STEP_MS: i64 = 2_000;
const DRAWN_MARK: &[u8; 8] = b"GIDRAW01";
const SHOW_FOUND_EVERY: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 0 } else { 2_000 });
const MANY_GONE: usize = 100;
const TELLING_DIGITS: usize = 12;

fn last_digits(path: &str) -> u64 {
    path.bytes()
        .rev()
        .filter(u8::is_ascii_digit)
        .take(TELLING_DIGITS)
        .fold(1, |key, digit| key * 10 + u64::from(digit - b'0'))
}

fn other_spellings(conn: &Connection, paths: &[&Path]) -> LibraryResult<Vec<OtherSpelling>> {
    let digits: HashSet<u64> = paths
        .iter()
        .map(|path| last_digits(&path.to_string_lossy()))
        .collect();
    let mut folded: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, path) in paths.iter().enumerate() {
        folded.entry(folded_path(path)).or_default().push(index);
    }
    let mut stmt = conn.prepare_cached("SELECT id, path FROM shots")?;
    let mut rows = stmt.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let text = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
        if !digits.contains(&last_digits(text)) {
            continue;
        }
        let other = Path::new(text);
        for of in folded.get(&folded_path(other)).into_iter().flatten() {
            if paths[*of].as_os_str() != other.as_os_str() {
                found.push(OtherSpelling {
                    of: *of,
                    id: row.get(0)?,
                    path: other.to_owned(),
                });
            }
        }
    }
    Ok(found)
}

fn is_shown(conn: &Connection, id: i64) -> LibraryResult<bool> {
    Ok(
        conn.query_row("SELECT missing = 0 FROM shots WHERE id = ?1", [id], |row| {
            row.get(0)
        })?,
    )
}

fn shown_spellings(conn: &Connection, paths: &[&Path]) -> LibraryResult<Vec<OtherSpelling>> {
    let mut shown = Vec::new();
    for other in other_spellings(conn, paths)? {
        if is_shown(conn, other.id)? {
            shown.push(other);
        }
    }
    Ok(shown)
}

fn live_row_at(conn: &Connection, path: &Path) -> LibraryResult<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM shots WHERE path = ?1 AND missing = 0",
            [path_text(path)],
            |row| row.get(0),
        )
        .optional()?)
}

fn apply_respelt(conn: &Connection, respelt: &Respelt) -> LibraryResult<bool> {
    if !respelt.to.is_file() || live_row_at(conn, &respelt.to)?.is_some() {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM shots WHERE path = ?1 AND missing = 1",
        [path_text(&respelt.to)],
    )?;
    let changed = conn.execute(
        "UPDATE shots SET path = ?1, thumb_path = ?2 WHERE id = ?3 AND path = ?4",
        params![
            path_text(&respelt.to),
            path_text(&thumb_path(&respelt.to)),
            respelt.id,
            path_text(&respelt.from),
        ],
    )?;
    Ok(changed > 0)
}

fn apply_twin(conn: &Connection, from: i64, to: i64) -> LibraryResult<bool> {
    let path_of = |id: i64| {
        conn.query_row(
            "SELECT path FROM shots WHERE id = ?1 AND missing = 0",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()
    };
    let (Some(twin), Some(kept)) = (path_of(from)?, path_of(to)?) else {
        return Ok(false);
    };
    if !same_file(Path::new(&twin), Path::new(&kept)) {
        return Ok(false);
    }
    take_over(conn, from, to)?;
    conn.execute("DELETE FROM shots WHERE id = ?1", [from])?;
    Ok(true)
}

fn skip_if_waiting(conn: &Connection, id: i64) -> LibraryResult<()> {
    conn.execute(
        "UPDATE shots SET ai_state = 3 WHERE id = ?1 AND ai_state = 0",
        [id],
    )?;
    Ok(())
}

fn insert_found(conn: &Connection, shot: &PreparedShot) -> LibraryResult<Option<i64>> {
    let known: Option<i64> = conn
        .query_row(
            "SELECT id FROM shots WHERE path = ?1",
            [path_text(&shot.path)],
            |row| row.get(0),
        )
        .optional()?;
    if known.is_some() || !shot.path.is_file() {
        return Ok(None);
    }
    insert_prepared(conn, shot).map(Some)
}

fn take_over(conn: &Connection, from: i64, to: i64) -> LibraryResult<()> {
    conn.execute(
        "UPDATE shots SET
            captured_at = was.captured_at,
            mode = coalesce(was.mode, shots.mode),
            app = coalesce(was.app, shots.app),
            window_title = coalesce(was.window_title, shots.window_title),
            width = CASE WHEN shots.width > 0 THEN shots.width ELSE was.width END,
            height = CASE WHEN shots.width > 0 THEN shots.height ELSE was.height END,
            duration_ms = coalesce(shots.duration_ms, was.duration_ms),
            keep = max(shots.keep, was.keep),
            notes = CASE
                WHEN trim(was.notes) = '' OR was.notes = shots.notes THEN shots.notes
                WHEN trim(shots.notes) = '' THEN was.notes
                ELSE shots.notes || char(10) || was.notes END,
            ocr_text = CASE WHEN shots.ocr_state = 0 THEN was.ocr_text ELSE shots.ocr_text END,
            ocr_words = CASE WHEN shots.ocr_state = 0 THEN was.ocr_words ELSE shots.ocr_words END,
            ocr_state = CASE WHEN shots.ocr_state = 0 THEN was.ocr_state ELSE shots.ocr_state END,
            ai_description = CASE WHEN shots.ai_state = 0 THEN was.ai_description ELSE shots.ai_description END,
            ai_category = CASE WHEN shots.ai_state = 0 THEN was.ai_category ELSE shots.ai_category END,
            ai_model = CASE WHEN shots.ai_state = 0 THEN was.ai_model ELSE shots.ai_model END,
            ai_state = CASE WHEN shots.ai_state = 0 THEN was.ai_state ELSE shots.ai_state END
         FROM (SELECT * FROM shots WHERE id = ?1) AS was
         WHERE shots.id = ?2",
        params![from, to],
    )?;
    for table in ["shot_tags", "shot_ai_tags"] {
        conn.execute(
            &format!("INSERT OR IGNORE INTO {table} (shot_id, tag) SELECT ?2, tag FROM {table} WHERE shot_id = ?1"),
            params![from, to],
        )?;
    }
    Ok(())
}

fn bring_back(conn: &Connection, ids: &[i64], skips_found: bool) -> LibraryResult<usize> {
    let mut back = 0;
    for id in ids {
        back += conn.execute(
            "UPDATE shots SET missing = 0,
                    ai_state = CASE WHEN ?2 AND ai_state = 0 THEN 3 ELSE ai_state END
             WHERE id = ?1 AND missing = 1",
            params![id, skips_found],
        )?;
    }
    Ok(back)
}

fn insert_prepared(conn: &Connection, shot: &PreparedShot) -> LibraryResult<i64> {
    let recording = shot.kind.is_recording();
    conn.execute(
        "INSERT INTO shots (id, path, thumb_path, captured_at, mode, app, window_title, width, height,
                            kind, duration_ms, bytes, ocr_text, ocr_state, ai_state, modified_at)
         VALUES ((SELECT id + 1 FROM last_shot), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11,
                 CASE WHEN ?12 THEN '' END, CASE WHEN ?12 THEN 1 ELSE 0 END,
                 CASE WHEN ?12 THEN 3 ELSE 0 END, ?13)
         ON CONFLICT (path) DO UPDATE SET
            thumb_path = excluded.thumb_path,
            captured_at = excluded.captured_at,
            mode = coalesce(excluded.mode, mode),
            app = excluded.app,
            window_title = excluded.window_title,
            width = CASE WHEN excluded.width > 0 THEN excluded.width ELSE width END,
            height = CASE WHEN excluded.width > 0 THEN excluded.height ELSE height END,
            kind = excluded.kind,
            duration_ms = coalesce(excluded.duration_ms, duration_ms),
            bytes = coalesce(excluded.bytes, bytes),
            modified_at = coalesce(excluded.modified_at, modified_at)",
        params![
            path_text(&shot.path),
            path_text(&shot.thumb_path),
            shot.captured_at,
            shot.mode,
            shot.app,
            shot.window_title,
            shot.width,
            shot.height,
            shot.kind.as_str(),
            shot.duration_ms.map(|ms| ms as i64),
            shot.bytes.map(|bytes| bytes as i64),
            recording,
            modified_at(&shot.path),
        ],
    )?;
    Ok(conn.query_row(
        "SELECT id FROM shots WHERE path = ?1",
        [path_text(&shot.path)],
        |row| row.get(0),
    )?)
}

fn separate_shared_thumbnails(conn: &Connection) -> LibraryResult<Vec<PathBuf>> {
    let mut stmt = conn.prepare(
        "SELECT g.id, g.thumb_path FROM shots g
         JOIN shots v ON v.thumb_path = g.thumb_path AND v.kind = 'video'
         WHERE g.kind = 'gif'",
    )?;
    let shared: Vec<(i64, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    shared
        .into_iter()
        .map(|(id, thumb)| {
            let thumb = PathBuf::from(thumb);
            conn.execute(
                "UPDATE shots SET thumb_path = ?1 WHERE id = ?2",
                params![path_text(&thumb.with_extension("gif.png")), id],
            )?;
            Ok(thumb)
        })
        .collect()
}

fn unused_thumbnails(conn: &Connection, thumbs: Vec<PathBuf>) -> LibraryResult<Vec<PathBuf>> {
    if thumbs.is_empty() {
        return Ok(thumbs);
    }
    let mut stmt = conn.prepare("SELECT thumb_path FROM shots WHERE missing = 0")?;
    let used: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .map(|thumb| thumb.map(|thumb| folded_path(Path::new(&thumb))))
        .collect::<Result<_, _>>()?;
    Ok(thumbs
        .into_iter()
        .filter(|thumb| !used.contains(&folded_path(thumb)))
        .collect())
}

fn thumbnail_bytes(shot: &Shot, ffmpeg: Option<&Path>) -> LibraryResult<Vec<u8>> {
    if shot.thumb_path.is_file() {
        return Ok(fs::read(&shot.thumb_path)?);
    }
    let image = match shot.kind {
        ShotKind::Video => {
            let ffmpeg = ffmpeg.ok_or(LibraryError::NoPreview)?;
            let at = crate::ffmpeg::preview_at_ms(shot.duration_ms);
            crate::ffmpeg::video_frame(ffmpeg, &shot.path, at, THUMB_SIZE)
                .map_err(|err| LibraryError::Io(io::Error::other(err)))?
        }
        _ if is_edited(&shot.path) => return Err(LibraryError::NoThumbnail),
        _ => crate::picture::open(&shot.path)?,
    };
    let png = encode_thumbnail(&image)?;
    let saved = write_thumb_atomic(&shot.thumb_path, &png).map_err(LibraryError::from);
    log_unsaved(&shot.thumb_path, saved);
    if shot.kind != ShotKind::Video {
        date_like(&shot.path, &shot.thumb_path);
    }
    Ok(png)
}

pub(crate) fn shot_from_row(row: &Row<'_>) -> rusqlite::Result<Shot> {
    let path = PathBuf::from(row.get::<_, String>(1)?);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kind = ShotKind::from_column(&row.get::<_, String>(12)?);
    let thumb_path = PathBuf::from(row.get::<_, String>(2)?);
    let (edited_at, thumb_stale) = edit_state(kind, &path, &thumb_path);
    Ok(Shot {
        id: row.get(0)?,
        file_name,
        path,
        thumb_path,
        captured_at: row.get(3)?,
        mode: row.get(4)?,
        app: row.get(5)?,
        window_title: row.get(6)?,
        width: row.get(7)?,
        height: row.get(8)?,
        tags: Vec::new(),
        notes: row.get(9)?,
        ai_description: row.get(10)?,
        ai_category: row.get(11)?,
        ai_tags: Vec::new(),
        ai_waiting: kind == ShotKind::Image && row.get::<_, i64>(16)? == 0,
        kind,
        duration_ms: row.get::<_, Option<i64>>(13)?.map(|ms| ms.max(0) as u64),
        bytes: row
            .get::<_, Option<i64>>(14)?
            .map(|bytes| bytes.max(0) as u64),
        keep: row.get::<_, i64>(15)? != 0,
        edited_at,
        thumb_stale,
    })
}

fn is_drawn_since(capture: &Path, thumb: &Path) -> bool {
    modified_at(thumb).is_some_and(|drawn| {
        modified_at(capture).is_none_or(|taken| drawn + FILE_TIME_STEP_MS >= taken)
    })
}

fn is_edited(png: &Path) -> bool {
    capture::annotations_path(png).is_file()
}

fn edit_state(kind: ShotKind, path: &Path, thumb: &Path) -> (Option<i64>, bool) {
    if kind.is_recording() {
        return (None, false);
    }
    let Some(edited_at) = modified_at(&capture::annotations_path(path)) else {
        return (None, false);
    };
    let stale = modified_at(thumb).is_none_or(|drawn| drawn < edited_at)
        || !is_drawn_by_this_version(thumb);
    (Some(edited_at), stale)
}

fn is_drawn_by_this_version(thumb: &Path) -> bool {
    let mut mark = [0; DRAWN_MARK.len()];
    fs::File::open(thumb)
        .and_then(|mut file| {
            file.seek(io::SeekFrom::End(-(DRAWN_MARK.len() as i64)))?;
            file.read_exact(&mut mark)
        })
        .is_ok_and(|()| mark == *DRAWN_MARK)
}

pub(crate) fn modified_at(path: &Path) -> Option<i64> {
    fs::metadata(path)
        .ok()
        .filter(|meta| meta.is_file())
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|age| age.as_millis() as i64)
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn canonical(path: &Path) -> PathBuf {
    let real = match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) if is_link(path) => {
            let folder = if folder.as_os_str().is_empty() {
                Path::new(".")
            } else {
                folder
            };
            fs::canonicalize(folder).map(|folder| folder.join(name))
        }
        _ => fs::canonicalize(path),
    };
    real.unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|dir| dir.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

pub fn thumb_path(png: &Path) -> PathBuf {
    let parent = png.parent().unwrap_or_else(|| Path::new(""));
    let month = parent.file_name().filter(|name| is_month_folder(name));
    let month_root = parent.parent().filter(|root| {
        root.file_name()
            .is_some_and(|name| name == ORIGINALS_DIR || name == RECORDINGS_DIR)
    });
    let (media_root, month) = match (month, month_root) {
        (Some(month), Some(root)) => (root, Some(month)),
        _ => (parent, None),
    };
    let folder = if media_root
        .file_name()
        .is_some_and(|name| name == ORIGINALS_DIR)
    {
        media_root.parent().unwrap_or(media_root)
    } else {
        media_root
    };
    let mut cache = folder.join(THUMBS_DIR);
    if let Some(month) = month {
        cache.push(month);
    }
    let stem = png
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    cache.join(format!("{stem}.png"))
}

pub fn ensure_thumbnail(png: &Path, thumb: &Path) -> LibraryResult<()> {
    if thumb.is_file() {
        return Ok(());
    }
    if let Some(dir) = thumb.parent() {
        fs::create_dir_all(dir)?;
    }
    make_thumbnail(png, &crate::picture::open(png)?, thumb)
}

fn make_thumbnail(png: &Path, image: &image::DynamicImage, thumb: &Path) -> LibraryResult<()> {
    write_thumb_atomic(thumb, &encode_thumbnail(image)?)?;
    date_like(png, thumb);
    Ok(())
}

fn date_like(png: &Path, thumb: &Path) {
    if !thumb.is_file() {
        return;
    }
    if let Ok(taken) = fs::metadata(png).and_then(|meta| meta.modified()) {
        let stamped = fs::File::options()
            .write(true)
            .open(thumb)
            .and_then(|file| file.set_modified(taken));
        if let Err(err) = stamped {
            eprintln!("Grab-it: could not date {}: {err}", thumb.display());
        }
    }
}

pub fn save_thumbnail(
    capture: &Path,
    png: &[u8],
    thumb: &Path,
    drawn_from: i64,
) -> LibraryResult<()> {
    let newer = |path: &Path| modified_at(path).is_some_and(|saved| saved > drawn_from);
    let sidecar = capture::annotations_path(capture);
    if newer(&sidecar) {
        return Err(LibraryError::OutOfDate);
    }
    let image = crate::picture::from_png(png)?;
    let mut drawn = encode_thumbnail(&image)?;
    drawn.extend_from_slice(DRAWN_MARK);
    write_thumb_atomic(thumb, &drawn)?;
    let stamp = UNIX_EPOCH + std::time::Duration::from_millis(drawn_from.max(0) as u64);
    fs::File::options()
        .write(true)
        .open(thumb)
        .and_then(|file| file.set_modified(stamp))?;
    Ok(())
}

fn thumbnail_size(width: u32, height: u32, max: u32) -> (u32, u32) {
    let wratio = f64::from(max) / f64::from(width.max(1));
    let hratio = f64::from(max) / f64::from(height.max(1));
    let ratio = f64::min(wratio, hratio);
    let nw = ((f64::from(width) * ratio).round() as u64).max(1);
    let nh = ((f64::from(height) * ratio).round() as u64).max(1);
    if nw > u64::from(u32::MAX) {
        let ratio = f64::from(u32::MAX) / f64::from(width);
        (
            u32::MAX,
            ((f64::from(height) * ratio).round() as u32).max(1),
        )
    } else if nh > u64::from(u32::MAX) {
        let ratio = f64::from(u32::MAX) / f64::from(height);
        (((f64::from(width) * ratio).round() as u32).max(1), u32::MAX)
    } else {
        (nw as u32, nh as u32)
    }
}

fn write_thumb_atomic(thumb: &Path, png: &[u8]) -> io::Result<()> {
    if let Some(dir) = thumb.parent() {
        fs::create_dir_all(dir)?;
    }
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let tmp = thumb.with_file_name(format!(
        "{}-{}.tmp",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let written = fs::write(&tmp, png).and_then(|()| fs::rename(&tmp, thumb));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

fn log_unsaved(thumb: &Path, saved: LibraryResult<()>) {
    if let Err(err) = saved {
        eprintln!("Grab-it: could not save {}: {err}", thumb.display());
    }
}

fn box_thumbnail_rgba(src: &image::RgbaImage, dst_w: u32, dst_h: u32) -> image::RgbaImage {
    let (src_w, src_h) = src.dimensions();
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return image::RgbaImage::new(dst_w.max(1), dst_h.max(1));
    }
    let src_raw = src.as_raw();
    let src_stride = src_w as usize * 4;
    let dst_w_u = dst_w as usize;
    let dst_h_u = dst_h as usize;

    let mut x_ranges = Vec::with_capacity(dst_w_u);
    for dx in 0..dst_w_u {
        let x0 = dx * src_w as usize / dst_w_u;
        let x1 = ((dx + 1) * src_w as usize / dst_w_u)
            .max(x0 + 1)
            .min(src_w as usize);
        x_ranges.push((x0, x1));
    }

    let mut out = Vec::with_capacity(dst_w_u * dst_h_u * 4);
    let mut accum = vec![[0u32; 4]; dst_w_u];
    for dy in 0..dst_h_u {
        let y0 = dy * src_h as usize / dst_h_u;
        let y1 = ((dy + 1) * src_h as usize / dst_h_u)
            .max(y0 + 1)
            .min(src_h as usize);
        let y_count = (y1 - y0) as u32;
        accum.fill([0; 4]);
        for y in y0..y1 {
            let row = &src_raw[y * src_stride..(y + 1) * src_stride];
            for (acc, &(x0, x1)) in accum.iter_mut().zip(&x_ranges) {
                for &[r, g, b, a] in row[x0 * 4..x1 * 4].as_chunks::<4>().0 {
                    acc[0] += u32::from(r);
                    acc[1] += u32::from(g);
                    acc[2] += u32::from(b);
                    acc[3] += u32::from(a);
                }
            }
        }
        for (acc, &(x0, x1)) in accum.iter().zip(&x_ranges) {
            let count = y_count * (x1 - x0) as u32;
            let half = count / 2;
            out.extend_from_slice(&[
                ((acc[0] + half) / count) as u8,
                ((acc[1] + half) / count) as u8,
                ((acc[2] + half) / count) as u8,
                ((acc[3] + half) / count) as u8,
            ]);
        }
    }
    image::RgbaImage::from_raw(dst_w, dst_h, out).expect("buffer size matches dst_w * dst_h * 4")
}

fn encode_thumbnail_rgba(image: &image::RgbaImage) -> LibraryResult<Vec<u8>> {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let resized;
    let small = if image.width() > THUMB_SIZE || image.height() > THUMB_SIZE {
        let (nw, nh) = thumbnail_size(image.width(), image.height(), THUMB_SIZE);
        resized = box_thumbnail_rgba(image, nw, nh);
        &resized
    } else {
        image
    };
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(
        small.as_raw(),
        small.width(),
        small.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(png)
}

fn encode_thumbnail(image: &image::DynamicImage) -> LibraryResult<Vec<u8>> {
    if let image::DynamicImage::ImageRgba8(rgba) = image {
        return encode_thumbnail_rgba(rgba);
    }
    let small = if image.width() > THUMB_SIZE || image.height() > THUMB_SIZE {
        image.thumbnail(THUMB_SIZE, THUMB_SIZE)
    } else {
        image.clone()
    };
    let mut png = Vec::new();
    small.write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))?;
    Ok(png)
}

fn read_meta(png: &Path) -> Option<CaptureMeta> {
    capture::read_meta(png)
}

fn modified_millis(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|age| age.as_millis() as i64)
        .unwrap_or(0)
}

fn media_entries(dir: &Path) -> io::Result<impl Iterator<Item = fs::DirEntry>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => Some(entries),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    Ok(entries.into_iter().flatten().filter_map(Result::ok))
}

pub(crate) fn media_root(path: &Path) -> &Path {
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    if parent.file_name().is_some_and(is_month_folder) {
        parent.parent().unwrap_or(parent)
    } else {
        parent
    }
}

const ABANDONED_AFTER: Duration = Duration::from_secs(60 * 60);

const KEPT_ENDING: &str =
    "A name can't end with .exporting or .muxing: Grab-it uses those for unfinished videos.";

fn is_unfinished(path: &Path) -> bool {
    has_unfinished_name(path) && !has_own_files(path)
}

fn has_own_files(video: &Path) -> bool {
    [
        capture::meta_path(video),
        capture::annotations_path(video),
        crate::record::cursor_path(video),
        crate::recording_editor::edits_path(video),
        crate::record::sound_path(video),
        crate::transcribe::transcript_path(video),
    ]
    .iter()
    .any(|path| path.exists())
}

fn has_unfinished_name(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        [
            crate::ffmpeg::MUXING_SUFFIX,
            crate::recording_editor::EXPORTING_SUFFIX,
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
    })
}

pub(crate) fn clean_up_unfinished(app: &AppHandle, save_folder: &Path) {
    let Some(state) = app.try_state::<LibraryState>() else {
        return;
    };
    if state.is_temporary() {
        return;
    }
    let known = state.lock().known();
    match known {
        Ok(known) => remove_unfinished(save_folder, &known, SystemTime::now()),
        Err(err) => eprintln!("Grab-it: could not look for unfinished recordings: {err}"),
    }
}

fn remove_unfinished(save_folder: &Path, known: &[KnownShot], now: SystemTime) {
    let listed: HashSet<&Path> = known.iter().map(|shot| shot.path.as_path()).collect();
    let abandoned = |path: &Path| {
        is_unfinished(path)
            && !listed.contains(path)
            && !listed.contains(canonical(path).as_path())
            && path
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= ABANDONED_AFTER)
    };
    match media_in(&save_folder.join(RECORDINGS_DIR), abandoned) {
        Ok(files) => {
            for path in files {
                if let Err(err) = fs::remove_file(&path) {
                    eprintln!("Grab-it: could not remove {}: {err}", path.display());
                }
            }
        }
        Err(err) => eprintln!("Grab-it: could not look for unfinished recordings: {err}"),
    }
}

pub(crate) fn media_in(
    root: &Path,
    matches_media: impl Fn(&Path) -> bool,
) -> LibraryResult<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in media_entries(root)? {
        let path = entry.path();
        if is_month_folder(&entry.file_name()) && entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            files.extend(media_entries(&path)?.filter_map(|child| {
                let path = child.path();
                (child.file_type().is_ok_and(|kind| kind.is_file()) && matches_media(&path))
                    .then_some(path)
            }));
        } else if path.is_file() && matches_media(&path) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

pub(crate) fn extra_files(shot: &Shot) -> Vec<PathBuf> {
    companion_files(&shot.path, shot.kind, &shot.thumb_path)
}

pub(crate) fn recording_files(video: &Path) -> Vec<PathBuf> {
    companion_files(video, ShotKind::Video, &thumb_path(video))
}

fn companion_files(path: &Path, kind: ShotKind, thumb: &Path) -> Vec<PathBuf> {
    let mut extras = vec![
        capture::meta_path(path),
        capture::annotations_path(path),
        thumb.to_path_buf(),
    ];
    if kind.is_recording() {
        extras.push(crate::record::cursor_path(path));
        extras.push(crate::recording_editor::edits_path(path));
        extras.push(crate::record::sound_path(path));
        extras.push(crate::transcribe::transcript_path(path));
    }
    extras
}

fn names_fit(shot: &Shot) -> bool {
    std::iter::once(shot.path.clone())
        .chain(extra_files(shot))
        .all(|path| {
            path.file_name()
                .is_none_or(|name| name.to_string_lossy().len() <= MAX_NAME_BYTES)
        })
}

const SYSTEM_FILES: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

fn is_foreign_folder(assets: &Path) -> bool {
    let entries = match fs::read_dir(assets) {
        Ok(entries) => entries,
        Err(err) => return err.kind() != io::ErrorKind::NotFound,
    };
    !entries.into_iter().all(|entry| {
        entry.is_ok_and(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && (SYSTEM_FILES.contains(&name.as_str()) || crate::editor::is_asset_name(&name))
        })
    })
}

fn is_foreign(companion: &Path, path: &Path) -> bool {
    if companion == capture::assets_dir(path) {
        is_foreign_folder(companion)
    } else {
        companion == capture::meta_path(path)
            && ShotKind::of_recording(path).is_none()
            && fs::read_to_string(companion)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .is_some_and(|meta| meta.get("capturedAt").is_none())
    }
}

fn loose_files(path: &Path) -> Vec<PathBuf> {
    let kind = ShotKind::of_recording(path).unwrap_or(ShotKind::Image);
    let thumb = thumb_path(path);
    let mut files = vec![path.to_path_buf()];
    if kind == ShotKind::Gif && has_video_beside(path) {
        return files;
    }
    if kind == ShotKind::Image {
        files.extend(crate::editor::annotation_files(path));
        if crate::editor::shares_its_name(path) {
            return files;
        }
        files.extend([capture::assets_dir(path), capture::meta_path(path)]);
        files.retain(|file| !is_foreign(file, path));
        return files;
    }
    files.push(capture::assets_dir(path));
    files.extend(
        companion_files(path, kind, &thumb)
            .into_iter()
            .filter(|companion| *companion != thumb),
    );
    files.retain(|file| !is_foreign(file, path));
    files
}

fn in_any_case(path: &Path, extension: &str) -> Vec<PathBuf> {
    let mut spellings = vec![String::new()];
    for letter in extension.chars() {
        let mut cases = vec![letter.to_ascii_lowercase(), letter.to_ascii_uppercase()];
        cases.dedup();
        spellings = spellings
            .iter()
            .flat_map(|start| cases.iter().map(move |letter| format!("{start}{letter}")))
            .collect();
    }
    spellings
        .iter()
        .map(|extension| path.with_extension(extension))
        .collect()
}

fn has_video_beside(gif: &Path) -> bool {
    in_any_case(gif, "mp4").iter().any(|video| video.is_file())
}

fn own_files(shot: &Shot) -> Vec<PathBuf> {
    if shot.kind == ShotKind::Gif && has_video_beside(&shot.path) {
        vec![shot.thumb_path.clone()]
    } else {
        extra_files(shot)
    }
}

fn sidecar_moves(shot: &Shot, target: &Shot) -> Vec<(PathBuf, PathBuf)> {
    let own = own_files(shot);
    extra_files(shot)
        .into_iter()
        .zip(extra_files(target))
        .filter(|(from, _)| own.contains(from))
        .collect()
}

pub(crate) fn trashed_files(shot: &Shot) -> Vec<PathBuf> {
    let mut files = vec![shot.path.clone(), capture::assets_dir(&shot.path)];
    files.extend(
        own_files(shot)
            .into_iter()
            .filter(|path| *path != shot.thumb_path),
    );
    files.retain(|file| !is_foreign(file, &shot.path));
    files
}

const MAX_COPIES: u32 = 999;

const MAX_NAME_CHARS: usize = 200;

const MAX_NAME_BYTES: usize = 255;

const BAD_NAME_CHARS: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

pub(crate) fn renamed_file_name(path: &Path, name: &str) -> LibraryResult<String> {
    let bad = |why: &str| Err(LibraryError::BadName(why.to_owned()));
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned());
    let mut stem = name.trim();
    if let Some(ext) = &extension {
        let suffix = format!(".{ext}");
        if stem.len() > suffix.len()
            && stem.is_char_boundary(stem.len() - suffix.len())
            && stem[stem.len() - suffix.len()..].eq_ignore_ascii_case(&suffix)
        {
            stem = stem[..stem.len() - suffix.len()].trim_end();
        }
    }
    if stem.is_empty() {
        return bad("Give it a name.");
    }
    if stem
        .chars()
        .any(|c| c.is_control() || BAD_NAME_CHARS.contains(&c))
    {
        return bad("A name can't contain / \\ : * ? \" < > | or control characters.");
    }
    if stem.starts_with('.') {
        return bad("A name can't start with a dot.");
    }
    if stem.ends_with('.') {
        return bad("A name can't end with a dot.");
    }
    if stem.chars().count() > MAX_NAME_CHARS {
        return bad("That name is too long.");
    }
    let device = stem.split('.').next().unwrap_or(stem).to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((device.starts_with("COM") || device.starts_with("LPT"))
            && device.len() == 4
            && device.as_bytes()[3].is_ascii_digit()
            && device.as_bytes()[3] != b'0');
    if reserved {
        return bad("Windows keeps that name for itself.");
    }
    let file_name = match extension {
        Some(ext) => format!("{stem}.{ext}"),
        None => stem.to_owned(),
    };
    if has_unfinished_name(Path::new(&file_name)) {
        return bad(KEPT_ENDING);
    }
    Ok(file_name)
}

fn moved_to(shot: &Shot, path: PathBuf) -> Shot {
    let mut moved = shot.clone();
    moved.file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    moved.thumb_path = thumb_path(&path);
    moved.path = path;
    moved
}

fn taken(to: &Path, from: Option<&Path>) -> bool {
    to.exists() && !from.is_some_and(|from| same_file(from, to))
}

fn sibling_recording(target: &Shot, current: Option<&Path>) -> Option<String> {
    if !target.kind.is_recording() {
        return None;
    }
    ["mp4", "gif"]
        .iter()
        .flat_map(|extension| in_any_case(&target.path, extension))
        .filter(|sibling| *sibling != target.path && taken(sibling, current))
        .find_map(|sibling| Some(sibling.file_name()?.to_string_lossy().into_owned()))
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::metadata(a), fs::metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

pub fn copy_files(shot: &Shot, target: &Shot) -> LibraryResult<PreparedShot> {
    copy_new(&shot.path, &target.path)?;
    if let Err(err) = copy_assets(
        &capture::assets_dir(&shot.path),
        &capture::assets_dir(&target.path),
    ) {
        fs::remove_file(&target.path)?;
        return Err(err);
    }
    for (from, to) in sidecar_moves(shot, target) {
        let Err(err) = copy_if_present(&from, &to) else {
            continue;
        };
        eprintln!(
            "Grab-it: could not copy {} to {}: {err}",
            from.display(),
            to.display()
        );
        if from != shot.thumb_path {
            for (_, copied) in sidecar_moves(shot, target) {
                let _ = remove_if_present(&copied);
            }
            remove_assets(&target.path);
            fs::remove_file(&target.path)?;
            return Err(err.into());
        }
    }
    if shot.kind == ShotKind::Video {
        crate::joins::rename_in(&target.path, &shot.path, &target.path);
    }
    Ok(PreparedShot {
        kind: shot.kind,
        path: target.path.clone(),
        thumb_path: target.thumb_path.clone(),
        captured_at: shot.captured_at,
        mode: shot.mode.clone(),
        app: shot.app.clone(),
        window_title: shot.window_title.clone(),
        width: shot.width,
        height: shot.height,
        duration_ms: shot.duration_ms,
        bytes: fs::metadata(&target.path)
            .map(|meta| meta.len())
            .ok()
            .or(shot.bytes),
    })
}

fn copy_if_present(from: &Path, to: &Path) -> io::Result<()> {
    if from.is_file() {
        fs::copy(from, to)?;
    }
    Ok(())
}

fn copy_assets(from: &Path, to: &Path) -> LibraryResult<()> {
    let mut entries = match fs::read_dir(from) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    fs::create_dir(to)?;
    let result = entries.try_for_each(|entry| -> LibraryResult<()> {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            copy_new(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    });
    if result.is_err() {
        fs::remove_dir_all(to)?;
    }
    result
}

fn copy_new(from: &Path, to: &Path) -> LibraryResult<()> {
    let mut source = fs::File::open(from)?;
    let mut copy = match fs::OpenOptions::new().write(true).create_new(true).open(to) {
        Ok(copy) => copy,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            let name = to
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(LibraryError::NameTaken(name));
        }
        Err(err) => return Err(err.into()),
    };
    if let Err(err) = io::copy(&mut source, &mut copy).and_then(|_| copy.sync_all()) {
        drop(copy);
        let _ = fs::remove_file(to);
        return Err(err.into());
    }
    Ok(())
}

const JPEG_QUALITY: u8 = 92;

fn export_format(target: &Path) -> Option<image::ImageFormat> {
    let extension = target.extension()?.to_string_lossy().to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some(image::ImageFormat::Png),
        "jpg" | "jpeg" => Some(image::ImageFormat::Jpeg),
        "webp" => Some(image::ImageFormat::WebP),
        _ => None,
    }
}

pub(crate) fn export_path(shot: &Shot, target: &Path) -> LibraryResult<PathBuf> {
    if !target.is_dir() {
        return Ok(target.to_path_buf());
    }
    let stem = shot
        .path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = shot
        .path
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..=MAX_COPIES {
        let name = if n == 1 {
            format!("{stem}{extension}")
        } else {
            format!("{stem} {n}{extension}")
        };
        let path = target.join(name);
        if !path.exists() {
            return Ok(path);
        }
    }
    Err(LibraryError::NameTaken(format!(
        "{stem} {MAX_COPIES}{extension}"
    )))
}

pub fn export_shot(shot: &Shot, target: &Path) -> Result<PathBuf, String> {
    let target = export_path(shot, target).map_err(to_message)?;
    crate::editor::check_export_target(&shot.path, &target)?;
    let protected = extra_files(shot)
        .into_iter()
        .any(|path| path == target || same_file(&path, &target));
    if protected {
        return Err("export would overwrite the original capture; choose another file".to_owned());
    }
    let source_extension = shot
        .path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let target_extension = target
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let format = if shot.kind.is_recording() {
        if target_extension != source_extension {
            return Err(format!(
                "A recording is exported as it is: give the file a .{source_extension} name."
            ));
        }
        None
    } else {
        let format = export_format(&target).ok_or(
            "A screenshot exports as .png, .jpg or .webp: give the file one of those names.",
        )?;
        (format != image::ImageFormat::Png || !crate::picture::is_png(&shot.path)).then_some(format)
    };
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = target.with_file_name(format!(".{name}.{}.export.tmp", std::process::id()));
    let written = match format {
        None => fs::copy(&shot.path, &tmp)
            .map(|_| ())
            .map_err(|err| format!("could not export it: {err}")),
        Some(format) => crate::picture::open(&shot.path)
            .map_err(|err| format!("could not open {}: {err}", shot.path.display()))
            .and_then(|image| write_image(&image, format, &tmp)),
    }
    .and_then(|()| fs::rename(&tmp, &target).map_err(|err| format!("could not export it: {err}")));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.map(|()| target)
}

fn write_image(
    image: &image::DynamicImage,
    format: image::ImageFormat,
    path: &Path,
) -> Result<(), String> {
    use std::io::Write;
    if format == image::ImageFormat::WebP {
        crate::editor::check_webp_size((image.width(), image.height()))?;
    }
    let fail = |err: image::ImageError| format!("could not export it: {err}");
    let mut writer = io::BufWriter::new(
        fs::File::create(path).map_err(|err| format!("could not export it: {err}"))?,
    );
    match format {
        image::ImageFormat::Jpeg => image::DynamicImage::ImageRgb8(crate::picture::on_white(image))
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut writer,
                JPEG_QUALITY,
            ))
            .map_err(fail)?,
        image::ImageFormat::WebP => image::DynamicImage::ImageRgba8(image.to_rgba8())
            .write_with_encoder(image::codecs::webp::WebPEncoder::new_lossless(&mut writer))
            .map_err(fail)?,
        _ => image
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut writer))
            .map_err(fail)?,
    }
    writer
        .flush()
        .and_then(|()| writer.get_ref().sync_all())
        .map_err(|err| format!("could not export it: {err}"))
}

pub(crate) fn remove_assets(png: &Path) {
    let dir = capture::assets_dir(png);
    if is_foreign_folder(&dir) {
        return;
    }
    match fs::remove_dir_all(&dir) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => {
            eprintln!("Grab-it: could not delete {}: {err}", dir.display());
        }
        _ => {}
    }
}

pub(crate) fn unreachable(path: &Path) -> io::Error {
    io::Error::other(LibraryError::Unreachable(path.to_owned()))
}

pub(crate) fn require_reachable(path: &Path) -> io::Result<()> {
    if path.exists() || is_gone(path) {
        Ok(())
    } else {
        Err(unreachable(path))
    }
}

pub(crate) fn remove_original(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => require_reachable(path),
        removed => removed,
    }
}

pub(crate) fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag: String = tag
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_TAG_CHARS)
            .collect();
        if tag.is_empty()
            || out
                .iter()
                .any(|seen| seen.to_lowercase() == tag.to_lowercase())
        {
            continue;
        }
        out.push(tag);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Unopened {
    Newer,
    Unreadable,
}

pub struct LibraryState {
    library: Mutex<Library>,
    unopened: Option<Unopened>,
    handed_out: Mutex<HashMap<i64, Instant>>,
}

impl LibraryState {
    pub fn new(library: Library) -> Self {
        Self {
            library: Mutex::new(library),
            unopened: None,
            handed_out: Mutex::default(),
        }
    }

    pub fn is_temporary(&self) -> bool {
        self.unopened.is_some()
    }

    pub fn unopened(&self) -> Option<Unopened> {
        self.unopened
    }

    pub fn skip_found(&self, skip: bool) {
        self.lock().skip_found(skip || self.is_temporary());
    }

    pub fn lock(&self) -> MutexGuard<'_, Library> {
        self.library
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(test)]
    pub fn rescan(&self, save_folder: &Path, ffmpeg: Option<&Path>) -> LibraryResult<RescanReport> {
        self.rescan_around(save_folder, ffmpeg, &|_| false, &|| {})
    }

    pub fn rescan_around(
        &self,
        save_folder: &Path,
        ffmpeg: Option<&Path>,
        in_progress: &dyn Fn(&Path) -> bool,
        added: &dyn Fn(),
    ) -> LibraryResult<RescanReport> {
        let known = self.lock().known()?;
        let mut early = RescanReport::default();
        let mut waiting = Vec::new();
        let mut last = Instant::now();
        let mut scan = scan_files_telling(&known, save_folder, ffmpeg, &mut |shot| {
            waiting.push(shot.clone());
            if last.elapsed() < SHOW_FOUND_EVERY {
                return;
            }
            waiting.retain(|shot| !in_progress(&shot.path));
            let batch = ScanResult {
                new: std::mem::take(&mut waiting),
                ..Default::default()
            };
            let applied = self.lock().apply(&batch);
            match applied {
                Ok(report) => {
                    early.added += report.added;
                    early.refreshed += report.refreshed;
                    if report.changed() {
                        added();
                    }
                }
                Err(err) => eprintln!("Grab-it: could not add what was found so far: {err}"),
            }
            last = Instant::now();
        })?;
        scan.new.retain(|shot| !in_progress(&shot.path));
        scan.moved.retain(|(_, shot)| !in_progress(&shot.path));
        let mut report = self.lock().apply(&scan)?;
        report.added += early.added;
        report.refreshed += early.refreshed;
        Ok(report)
    }

    pub fn add_capture(&self, png: &Path) -> LibraryResult<Shot> {
        let prepared = prepare_capture(png)?;
        self.lock().insert(&prepared)
    }

    pub(crate) fn add_capture_image(
        &self,
        png: &Path,
        image: &image::RgbaImage,
        meta: &CaptureMeta,
        bytes: u64,
    ) -> LibraryResult<Shot> {
        let prepared = prepare_capture_from_image(png, image, meta, bytes)?;
        self.lock().insert(&prepared)
    }

    pub fn newest_image(&self) -> LibraryResult<Option<PathBuf>> {
        let paths = self.lock().image_paths()?;
        let mut folders: HashMap<PathBuf, bool> = HashMap::new();
        Ok(paths.into_iter().find(|path| {
            path.parent().is_some_and(|folder| {
                *folders
                    .entry(folder.to_owned())
                    .or_insert_with(|| folder.is_dir())
            }) && path.is_file()
        }))
    }

    fn handed_out_ids(&self) -> MutexGuard<'_, HashMap<i64, Instant>> {
        self.handed_out
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn handed_out(&self, id: i64) {
        self.handed_out_ids().insert(id, Instant::now());
    }

    pub fn look_again(&self) -> LibraryResult<bool> {
        let returned = self.find_returned()?;
        Ok(self.find_changed()? || returned)
    }

    pub fn find_changed(&self) -> LibraryResult<bool> {
        self.find_changed_at(Instant::now())
    }

    fn find_changed_at(&self, now: Instant) -> LibraryResult<bool> {
        let ids: Vec<i64> = self.handed_out_ids().keys().copied().collect();
        if ids.is_empty() {
            return Ok(false);
        }
        let known = self.lock().known_images(&ids)?;
        let mut found = false;
        for shot in &known {
            if !shot.path.is_file() {
                continue;
            }
            found |= self.reread(shot)?;
        }
        self.handed_out_ids().retain(|id, since| {
            !ids.contains(id)
                || (known.iter().any(|shot| shot.id == *id)
                    && now.saturating_duration_since(*since) < HANDED_OUT_FOR)
        });
        Ok(found)
    }

    fn reread(&self, shot: &KnownShot) -> LibraryResult<bool> {
        match changed_file(shot) {
            Ok(Some(changed)) => Ok(apply_changed(&self.lock().conn, &changed)? > 0),
            Ok(None) => Ok(false),
            Err(err) => {
                eprintln!("Grab-it: could not reread {}: {err}", shot.path.display());
                Ok(false)
            }
        }
    }

    pub fn find_returned(&self) -> LibraryResult<bool> {
        let missing = self.lock().missing()?;
        let mut folders: HashMap<PathBuf, bool> = HashMap::new();
        let mut back = Vec::new();
        for (id, path) in missing {
            let Some(folder) = path.parent() else {
                continue;
            };
            let there = *folders
                .entry(folder.to_owned())
                .or_insert_with(|| folder.is_dir());
            if there && path.is_file() {
                back.push((id, path));
            }
        }
        if back.is_empty() {
            return Ok(false);
        }
        let paths: Vec<&Path> = back.iter().map(|(_, path)| path.as_path()).collect();
        let shown = shown_spellings(&self.lock().conn, &paths)?;
        let held: HashSet<usize> = shown
            .iter()
            .filter(|other| same_file(&other.path, paths[other.of]))
            .map(|other| other.of)
            .collect();
        let free: Vec<i64> = back
            .iter()
            .enumerate()
            .filter(|(index, _)| !held.contains(index))
            .map(|(_, (id, _))| *id)
            .collect();
        let mut library = self.lock();
        let skips_found = library.skips_found;
        let tx = library.conn.transaction()?;
        let found = bring_back(&tx, &free, skips_found)?;
        tx.commit()?;
        Ok(found > 0)
    }

    pub fn duplicate(&self, id: i64) -> LibraryResult<Shot> {
        let known = self.lock().known_images(&[id])?;
        for shot in &known {
            self.reread(shot)?;
        }
        let (shot, target) = {
            let library = self.lock();
            let shot = library.get(id)?;
            let target = library.copy_target(&shot)?;
            (shot, target)
        };
        let prepared = PreparedShot {
            mode: shot.mode.clone(),
            ..copy_files(&shot, &target)?
        };
        self.add_copy(&shot, &prepared)
    }

    fn add_copy(&self, shot: &Shot, prepared: &PreparedShot) -> LibraryResult<Shot> {
        let mut library = self.lock();
        let tx = library.conn.transaction()?;
        for id in rows_at(&tx, &prepared.path)? {
            tx.execute("DELETE FROM shots WHERE id = ?1", [id])?;
        }
        let id = insert_prepared(&tx, prepared)?;
        tx.commit()?;
        let copy = library.get(id)?;
        if library.skips_found {
            skip_if_waiting(&library.conn, copy.id)?;
        }
        if !shot.notes.is_empty() {
            library.set_notes(copy.id, &shot.notes)?;
        }
        library.set_tags(copy.id, &shot.tags)
    }

    pub fn trash(&self, id: i64, remove: &crate::storage::RemoveFiles) -> LibraryResult<Shot> {
        let shot = self.lock().get(id)?;
        remove(&trashed_files(&shot), crate::settings::Removal::Trash)?;
        if let Err(err) = remove_if_present(&shot.thumb_path) {
            eprintln!(
                "Grab-it: could not delete {}: {err}",
                shot.thumb_path.display()
            );
        }
        self.lock().trashed(id)?;
        Ok(shot)
    }

    pub fn thumbnail(&self, id: i64, ffmpeg: Option<&Path>) -> LibraryResult<Vec<u8>> {
        let shot = self.lock().get(id)?;
        thumbnail_bytes(&shot, ffmpeg)
    }
}

pub fn open_for_app(data_dir: &Path) -> LibraryState {
    let path = data_dir.join(LIBRARY_FILE);
    match Library::open(&path) {
        Ok(library) => LibraryState::new(library),
        Err(err) => {
            eprintln!(
                "Grab-it: could not open {}, using a temporary library: {err}",
                path.display()
            );
            let library =
                Library::open_in_memory().expect("an in-memory SQLite database always opens");
            let state = LibraryState {
                library: Mutex::new(library),
                unopened: Some(match err {
                    LibraryError::TooNew(_) => Unopened::Newer,
                    _ => Unopened::Unreadable,
                }),
                handed_out: Mutex::default(),
            };
            state.skip_found(true);
            state
        }
    }
}

pub fn rescan_in_background(app: &AppHandle, save_folder: PathBuf) {
    let app = app.clone();
    std::thread::spawn(move || rescan_now(&app, &save_folder));
}

pub fn find_returned_in_background(app: &AppHandle) {
    static LOOKING: AtomicBool = AtomicBool::new(false);
    if LOOKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let found = app
            .try_state::<LibraryState>()
            .map_or(Ok(false), |state| state.look_again());
        LOOKING.store(false, Ordering::SeqCst);
        match found {
            Ok(true) => {
                let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
                crate::ocr::wake(&app);
                crate::ai::wake(&app);
            }
            Ok(false) => {}
            Err(err) => {
                eprintln!("Grab-it: could not look for returned or changed captures: {err}")
            }
        }
    });
}

pub fn rescan_now(app: &AppHandle, save_folder: &Path) {
    let Some(state) = app.try_state::<LibraryState>() else {
        return;
    };
    let ffmpeg = crate::ffmpeg::ready(app).map(|ready| ready.path);
    let report = state.rescan_around(
        save_folder,
        ffmpeg.as_deref(),
        &|path| crate::record::is_unsaved(app, path),
        &|| {
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        },
    );
    crate::ocr::wake(app);
    crate::ai::wake(app);
    match report {
        Ok(report) if report.changed() => {
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
        }
        Ok(_) => {}
        Err(err) => eprintln!(
            "Grab-it: could not scan {} for captures: {err}",
            save_folder.display()
        ),
    }
}

fn recordings(known: &[KnownShot]) -> Vec<PathBuf> {
    known
        .iter()
        .filter(|shot| shot.kind == ShotKind::Video)
        .map(|shot| shot.path.clone())
        .collect()
}

pub fn sweep_media_caches(app: &AppHandle) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    static SWEEPING: Mutex<()> = Mutex::new(());
    if WAITING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _turn = SWEEPING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        WAITING.store(false, Ordering::SeqCst);
        let (Some(state), Ok(cache)) =
            (app.try_state::<LibraryState>(), app.path().app_cache_dir())
        else {
            return;
        };
        if state.is_temporary() {
            return;
        }
        let known = state.lock().known();
        match known {
            Ok(known) => crate::waveform::sweep(&cache, &recordings(&known)),
            Err(err) => eprintln!("Grab-it: could not list the recordings: {err}"),
        }
    });
}

fn not_added(file: &Path, err: &LibraryError) -> String {
    eprintln!(
        "Grab-it: saved, but could not add {} to the library: {err}",
        file.display()
    );
    let full = match err {
        LibraryError::Sql(err) => err.sqlite_error_code() == Some(ErrorCode::DiskFull),
        LibraryError::Io(err) => err.kind() == io::ErrorKind::StorageFull,
        _ => false,
    };
    let why = if full { ": the disk is full" } else { "" };
    format!("Not added to the Library{why}. Grab-it tries again when it next starts.")
}

fn finish_record_capture(
    app: &AppHandle,
    png: &Path,
    result: LibraryResult<Shot>,
) -> Option<String> {
    match result {
        Ok(_) => {
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
            crate::ocr::wake(app);
            crate::ai::wake(app);
            None
        }
        Err(err) => Some(not_added(png, &err)),
    }
}

pub(crate) fn record_capture_image(
    app: &AppHandle,
    png: &Path,
    image: &image::RgbaImage,
    meta: &CaptureMeta,
    bytes: u64,
) -> Option<String> {
    let state = app.try_state::<LibraryState>()?;
    finish_record_capture(app, png, state.add_capture_image(png, image, meta, bytes))
}

pub fn record_capture(app: &AppHandle, png: &Path) {
    let Some(state) = app.try_state::<LibraryState>() else {
        return;
    };
    finish_record_capture(app, png, state.add_capture(png));
}

pub fn record_recording(app: &AppHandle, video: &Path, duration_ms: u64) -> Option<String> {
    let state = app.try_state::<LibraryState>()?;
    let ffmpeg = crate::ffmpeg::ready(app).map(|ready| ready.path);
    let result = prepare_recording(video, Some(duration_ms), ffmpeg.as_deref()).and_then(|found| {
        state.lock().insert(&PreparedShot {
            mode: Some(RECORDING_MODE.to_owned()),
            ..found
        })
    });
    match result {
        Ok(_) => {
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
            None
        }
        Err(err) => Some(not_added(video, &err)),
    }
}

fn to_message(err: LibraryError) -> String {
    err.to_string()
}

#[tauri::command]
#[specta::specta]
pub fn library_unopened(state: State<'_, LibraryState>) -> Option<Unopened> {
    state.unopened()
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_list(
    offset: u32,
    limit: u32,
    state: State<'_, LibraryState>,
) -> Result<ShotPage, String> {
    state.lock().list(offset, limit).map_err(to_message)
}

fn ffmpeg_for_preview(app: &AppHandle) -> Option<PathBuf> {
    use crate::ffmpeg::FfmpegStatus;
    let deadline = std::time::Instant::now() + PREVIEW_FFMPEG_WAIT;
    loop {
        if let Some(ready) = crate::ffmpeg::ready(app) {
            return Some(ready.path);
        }
        let preparing = matches!(
            crate::ffmpeg::status(app),
            FfmpegStatus::Checking | FfmpegStatus::Downloading { .. }
        );
        if !preparing || std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

const PREVIEW_FFMPEG_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

#[tauri::command(async)]
pub fn library_thumbnail(
    id: i64,
    app: AppHandle,
    state: State<'_, LibraryState>,
) -> Result<tauri::ipc::Response, String> {
    let shot = state.lock().get(id).map_err(to_message)?;
    let ffmpeg = if shot.kind == ShotKind::Video && !shot.thumb_path.is_file() {
        ffmpeg_for_preview(&app)
    } else {
        None
    };
    let bytes = state.thumbnail(id, ffmpeg.as_deref()).map_err(to_message)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_set_tags(
    id: i64,
    tags: Vec<String>,
    state: State<'_, LibraryState>,
) -> Result<Shot, String> {
    state.lock().set_tags(id, &tags).map_err(to_message)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_remove_ai_tag(
    id: i64,
    tag: String,
    state: State<'_, LibraryState>,
) -> Result<Shot, String> {
    state.lock().remove_ai_tag(id, &tag).map_err(to_message)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_set_keep(
    id: i64,
    keep: bool,
    state: State<'_, LibraryState>,
) -> Result<Shot, String> {
    state.lock().set_keep(id, keep).map_err(to_message)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_set_notes(
    id: i64,
    notes: String,
    state: State<'_, LibraryState>,
) -> Result<Shot, String> {
    state.lock().set_notes(id, &notes).map_err(to_message)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_delete(
    id: i64,
    app: AppHandle,
    state: State<'_, LibraryState>,
) -> Result<(), String> {
    let path = state.lock().get(id).map_err(to_message)?.path;
    refuse_while_exporting(&app, &path)?;
    close_editor(&app, &path);
    app.state::<TranscribeState>().cancel_for(&path);
    let shot = state.lock().delete(id).map_err(to_message)?;
    if shot.kind == ShotKind::Video {
        sweep_media_caches(&app);
    }
    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    Ok(())
}

pub(crate) fn refuse_while_exporting(app: &AppHandle, path: &Path) -> Result<(), String> {
    if app
        .state::<crate::recording_editor::RecordingEditorState>()
        .is_exporting(path)
    {
        return Err(
            "It is being exported. Wait for the export to finish, or cancel it first.".to_owned(),
        );
    }
    Ok(())
}

fn open_editor(app: &AppHandle, path: &Path) -> Option<WebviewWindow> {
    let editor = app.state::<EditorState>().label_for(path).or_else(|| {
        app.state::<crate::recording_editor::RecordingEditorState>()
            .label_for(path)
    });
    editor.and_then(|label| app.get_webview_window(&label))
}

fn close_editor(app: &AppHandle, path: &Path) {
    if let Some(window) = open_editor(app, path) {
        let _ = window.destroy();
    }
}

pub(crate) fn save_and_close_editor(app: &AppHandle, path: &Path) {
    if let Some(window) = open_editor(app, path) {
        closing::save_window(&window);
        let _ = window.destroy();
    }
}

pub(crate) fn move_to_trash(app: &AppHandle, path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    refuse_while_exporting(app, path)?;
    close_editor(app, path);
    app.state::<TranscribeState>().cancel_for(path);
    let state = app.state::<LibraryState>();
    let known = state.lock().id_for_path(path).map_err(to_message)?;
    match known {
        Some(id) => {
            let shot = state
                .trash(id, &crate::storage::remove_files)
                .map_err(to_message)?;
            if shot.kind == ShotKind::Video {
                sweep_media_caches(app);
            }
            let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
            Ok(())
        }
        None => crate::storage::remove_files(&loose_files(path), crate::settings::Removal::Trash)
            .map_err(|err| err.to_string()),
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_trash(
    id: i64,
    app: AppHandle,
    state: State<'_, LibraryState>,
) -> Result<(), String> {
    let path = state.lock().get(id).map_err(to_message)?.path;
    refuse_while_exporting(&app, &path)?;
    save_and_close_editor(&app, &path);
    app.state::<TranscribeState>().cancel_for(&path);
    let shot = state
        .trash(id, &crate::storage::remove_files)
        .map_err(|err| format!("could not move it to the Trash: {err}"))?;
    if shot.kind == ShotKind::Video {
        sweep_media_caches(&app);
    }
    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_rename(
    id: i64,
    name: String,
    app: AppHandle,
    state: State<'_, LibraryState>,
) -> Result<Shot, String> {
    let shot = state.lock().get(id).map_err(to_message)?;
    if !shot.path.is_file() {
        return Err(format!("{} no longer exists", shot.path.display()));
    }
    let target = state
        .lock()
        .rename_target(&shot, &name)
        .map_err(to_message)?;
    if target.is_some() {
        let editors = app.state::<crate::recording_editor::RecordingEditorState>();
        if let Some(joined) = editors
            .open_recordings()
            .into_iter()
            .find(|open| *open != shot.path && crate::joins::uses(open, &shot.path))
        {
            let name = joined.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!(
                "It is part of {name}, which is open in the video editor. Close that window first."
            ));
        }
        if let Some(open) = editors.undo_could_restore(&shot.path) {
            let name = open.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!(
                "Undo could bring it back into {name}, which is open in the video editor. Close that window first."
            ));
        }
        refuse_while_exporting(&app, &shot.path)?;
        if let Some(window) = open_editor(&app, &shot.path) {
            if closing::save_window(&window) != closing::Edits::Saved {
                return Err(
                    "The edits open in its editor could not be saved. Close that window first."
                        .into(),
                );
            }
            let _ = window.destroy();
        }
    }
    let renamed = app
        .state::<TranscribeState>()
        .follow_rename(&shot.path, || state.lock().rename(id, &name))
        .map_err(to_message)?;
    crate::steps::follow_rename(&shot.path, &renamed.path);
    crate::quick::follow_rename(&app, &shot.path, &renamed.path);
    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    Ok(renamed)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_duplicate(
    id: i64,
    app: AppHandle,
    state: State<'_, LibraryState>,
) -> Result<Shot, String> {
    existing_path(&app, id)?;
    let copy = state
        .duplicate(id)
        .map_err(|err| format!("could not duplicate it: {err}"))?;
    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    Ok(copy)
}

#[tauri::command]
#[specta::specta]
pub fn library_open_with_supported() -> bool {
    cfg!(any(target_os = "linux", target_os = "windows"))
}

#[tauri::command]
#[specta::specta]
pub async fn library_open_with(id: i64, app: AppHandle) -> Result<(), String> {
    let path = shared_path(&app, id)?;
    app.state::<LibraryState>().handed_out(id);
    #[cfg(target_os = "linux")]
    {
        crate::portal::open_with(&path).await
    }
    #[cfg(target_os = "windows")]
    {
        tauri::async_runtime::spawn_blocking(move || open_with_dialog(&path))
            .await
            .map_err(|err| format!("the Open With dialog failed: {err}"))?
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = path;
        Err("Open with is not available on this system.".into())
    }
}

#[cfg(target_os = "windows")]
fn open_with_dialog(path: &Path) -> Result<(), String> {
    use ::windows::Win32::Foundation::ERROR_CANCELLED;
    use ::windows::Win32::UI::Shell::{
        OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO, SHOpenWithDialog,
    };
    use ::windows::core::{HRESULT, PCWSTR};
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let info = OPENASINFO {
        pcszFile: PCWSTR(wide.as_ptr()),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
    };
    match unsafe { SHOpenWithDialog(None, &info) } {
        Ok(()) => Ok(()),
        Err(err) if err.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(()),
        Err(err) => Err(format!("could not show the Open With dialog: {err}")),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn library_open(id: i64, app: AppHandle) -> Result<(), String> {
    let shot = app
        .state::<LibraryState>()
        .lock()
        .get(id)
        .map_err(to_message)?;
    let path = shot.path;
    if !path.is_file() {
        return Err(format!("{} no longer exists", path.display()));
    }
    match shot.kind {
        ShotKind::Image => windows::show_editor(&app, &path).map_err(|err| err.to_string()),
        ShotKind::Video => {
            windows::show_recording_editor(&app, &path).map_err(|err| err.to_string())
        }
        ShotKind::Gif => play(&app, &path),
    }
}

fn play(app: &AppHandle, path: &Path) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(without_verbatim(path).to_string_lossy(), None::<&str>)
        .map_err(|err| format!("could not play the recording: {err}"))
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_play(id: i64, app: AppHandle) -> Result<(), String> {
    play(&app, &existing_path(&app, id)?)
}

fn existing_image(app: &AppHandle, id: i64) -> Result<PathBuf, String> {
    let kind = app
        .state::<LibraryState>()
        .lock()
        .get(id)
        .map_err(to_message)?
        .kind;
    if kind.is_recording() {
        return Err("That works on screenshots, not recordings.".into());
    }
    existing_path(app, id)
}

fn shared_path(app: &AppHandle, id: i64) -> Result<PathBuf, String> {
    existing_path(app, id).map(|path| without_verbatim(&path))
}

fn without_verbatim(path: &Path) -> PathBuf {
    if cfg!(windows) {
        path.to_str()
            .and_then(plain_windows_path)
            .map_or_else(|| path.to_path_buf(), PathBuf::from)
    } else {
        path.to_path_buf()
    }
}

fn plain_windows_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    let plain = match rest.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}"),
        None if rest.as_bytes().get(1..3) == Some(br":\") => rest.to_owned(),
        None => return None,
    };
    (plain.encode_utf16().count() < WINDOWS_MAX_PATH).then_some(plain)
}

fn existing_path(app: &AppHandle, id: i64) -> Result<PathBuf, String> {
    let path = app
        .state::<LibraryState>()
        .lock()
        .get(id)
        .map_err(to_message)?
        .path;
    if !path.is_file() {
        return Err(format!("{} no longer exists", path.display()));
    }
    Ok(path)
}

#[tauri::command(async)]
pub fn library_image(id: i64, app: AppHandle) -> Result<tauri::ipc::Response, String> {
    let path = existing_image(&app, id)?;
    let bytes =
        fs::read(&path).map_err(|err| format!("could not open {}: {err}", path.display()))?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShotAnnotations {
    pub annotations: Option<serde_json::Value>,
    pub scale_factor: Option<f64>,
    pub pointer: Option<capture::CapturedPointer>,
    pub show_pointer: bool,
    pub edited_at: Option<i64>,
}

pub fn shot_annotations(png: &Path, show_pointer: bool) -> Result<ShotAnnotations, String> {
    let edited_at = modified_at(&capture::annotations_path(png));
    let annotations = crate::editor::read_annotations(png)?;
    let meta = read_meta(png);
    let scale_factor = capture::valid_scale(meta.as_ref().and_then(|meta| meta.scale_factor));
    Ok(ShotAnnotations {
        annotations,
        scale_factor,
        pointer: meta.and_then(|meta| meta.pointer),
        show_pointer,
        edited_at,
    })
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_annotations(
    id: i64,
    app: AppHandle,
    window: WebviewWindow,
) -> Result<ShotAnnotations, String> {
    annotations_to_draw(&existing_image(&app, id)?, &app, &window)
}

pub(crate) fn annotations_to_draw(
    png: &Path,
    app: &AppHandle,
    window: &WebviewWindow,
) -> Result<ShotAnnotations, String> {
    let show_pointer = lock(&app.state::<SettingsState>())
        .get()
        .editor
        .show_pointer
        .unwrap_or(false);
    let mut saved = shot_annotations(png, show_pointer)?;
    if saved.scale_factor.is_none() {
        saved.scale_factor = capture::valid_scale(window.scale_factor().ok());
    }
    Ok(saved)
}

#[tauri::command(async)]
pub fn library_asset_image(
    id: i64,
    name: String,
    app: AppHandle,
) -> Result<tauri::ipc::Response, String> {
    crate::editor::read_asset(&existing_image(&app, id)?, &name).map(tauri::ipc::Response::new)
}

#[tauri::command(async)]
pub fn library_save_thumbnail(
    request: tauri::ipc::Request<'_>,
    app: AppHandle,
) -> Result<(), String> {
    let id = request
        .headers()
        .get(THUMBNAIL_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .ok_or("missing the capture's id")?;
    let drawn_from = request
        .headers()
        .get(THUMBNAIL_EDITED_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
        .ok_or("missing when the edits were saved")?;
    let tauri::ipc::InvokeBody::Raw(png) = request.body() else {
        return Err("expected image bytes".to_owned());
    };
    let shot = app
        .state::<LibraryState>()
        .lock()
        .get(id)
        .map_err(to_message)?;
    if shot.kind.is_recording() {
        return Err("That works on screenshots, not recordings.".into());
    }
    save_thumbnail(&shot.path, png, &shot.thumb_path, drawn_from).map_err(to_message)
}

pub const THUMBNAIL_ID_HEADER: &str = "x-grab-it-shot";
pub const THUMBNAIL_EDITED_HEADER: &str = "x-grab-it-edited";

#[tauri::command(async)]
#[specta::specta]
pub fn library_copy(id: i64, app: AppHandle) -> Result<(), String> {
    crate::quick::copy_file(&app, &existing_image(&app, id)?)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_copy_file(id: i64, app: AppHandle) -> Result<(), String> {
    let path = shared_path(&app, id)?;
    crate::file_clipboard::copy_files(&app, &[path])
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_export(
    id: i64,
    target: PathBuf,
    app: AppHandle,
    state: State<'_, LibraryState>,
) -> Result<PathBuf, String> {
    existing_path(&app, id)?;
    let shot = state.lock().get(id).map_err(to_message)?;
    export_shot(&shot, &target)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_text(id: i64, state: State<'_, LibraryState>) -> Result<ShotText, String> {
    state.lock().text(id).map_err(to_message)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_words(
    id: i64,
    state: State<'_, LibraryState>,
) -> Result<Option<Vec<OcrLine>>, String> {
    state.lock().lines(id).map_err(to_message)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_shot_id(
    path: PathBuf,
    state: State<'_, LibraryState>,
) -> Result<Option<i64>, String> {
    state.lock().id_for_path(&path).map_err(to_message)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_copy_text(id: i64, app: AppHandle) -> Result<String, String> {
    let library = app.state::<LibraryState>();
    let known = library.lock().text(id).map_err(to_message)?;
    let text = match known {
        ShotText::Read { text } => text,
        ShotText::Waiting | ShotText::Failed => {
            let path = existing_image(&app, id)?;
            let image = crate::picture::open(&path)
                .map_err(|err| format!("could not open {}: {err}", path.display()))?
                .into_rgba8();
            let lines = crate::ocr::read_now(&app, &image)
                .map_err(|err| format!("could not read the text: {err}"))?;
            let text = crate::ocr::lines_text(&lines);
            match crate::ocr::store_text(&library, id, &lines, &image) {
                Ok(stored) => {
                    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
                    crate::ai::wake(&app);
                    stored
                }
                Err(err) => {
                    eprintln!("Grab-it: could not store the text of shot {id}: {err}");
                    text
                }
            }
        }
    };
    if text.trim().is_empty() {
        return Err("No text found in this capture.".into());
    }
    crate::file_clipboard::copy_text(&app, &text)
        .map_err(|err| format!("could not copy the text: {err}"))?;
    Ok(text)
}

#[tauri::command]
#[specta::specta]
pub async fn library_pin(id: i64, app: AppHandle) -> Result<(), String> {
    crate::pin::open(&app, &existing_image(&app, id)?, false)
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_reveal(id: i64, app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .reveal_item_in_dir(existing_path(&app, id)?)
        .map_err(|err| format!("could not show the capture in its folder: {err}"))
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_open_folder(id: i64, app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let path = shared_path(&app, id)?;
    let folder = path
        .parent()
        .ok_or_else(|| format!("{} has no folder", path.display()))?;
    app.opener()
        .open_path(folder.to_string_lossy(), None::<&str>)
        .map_err(|err| format!("could not open the folder: {err}"))
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_open_external(id: i64, app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let path = shared_path(&app, id)?;
    app.state::<LibraryState>().handed_out(id);
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|err| format!("could not open the file: {err}"))
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_copy_path(id: i64, app: AppHandle) -> Result<String, String> {
    let path = shared_path(&app, id)?.to_string_lossy().into_owned();
    crate::file_clipboard::copy_text(&app, &path)
        .map_err(|err| format!("could not copy the path: {err}"))?;
    Ok(path)
}

pub fn current_save_folder(app: &AppHandle) -> PathBuf {
    lock(&app.state::<SettingsState>())
        .get()
        .save_folder
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{CaptureMode, Foreground, save_capture};
    use chrono::{Local, TimeZone};
    use image::{Rgba, RgbaImage};
    use tempfile::TempDir;

    fn time(second: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 3, 7, 9, 5, second).unwrap()
    }

    fn shoot(folder: &Path, second: u32, size: (u32, u32)) -> PathBuf {
        let image = RgbaImage::from_pixel(size.0, size.1, Rgba([10, 20, 30, 255]));
        let foreground = Foreground {
            app: Some("firefox".into()),
            window_title: Some("Docs".into()),
        };
        save_capture(
            &crate::media::SaveDestination::flat(folder),
            &image,
            CaptureMode::Region,
            &foreground,
            None,
            time(second),
        )
        .unwrap()
        .path
    }

    fn names(library: &Library) -> Vec<String> {
        library
            .list(0, MAX_PAGE)
            .unwrap()
            .shots
            .into_iter()
            .map(|shot| shot.file_name)
            .collect()
    }

    #[test]
    fn paths_shared_with_other_windows_apps_lose_the_verbatim_prefix() {
        let plain = |path: &str| plain_windows_path(path);
        assert_eq!(
            plain(r"\\?\C:\Users\me\shot.png").as_deref(),
            Some(r"C:\Users\me\shot.png")
        );
        assert_eq!(
            plain(r"\\?\UNC\nas\pictures\shot.png").as_deref(),
            Some(r"\\nas\pictures\shot.png")
        );
        assert_eq!(plain(r"C:\Users\me\shot.png"), None);
        assert_eq!(plain(r"\\?\Volume{b75e2c83}\shot.png"), None);
        assert_eq!(plain(&format!(r"\\?\C:\{}.png", "a".repeat(260))), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_real_canonical_path_loses_its_verbatim_prefix() {
        let dir = TempDir::new().unwrap();
        let png = dir.path().join("shot.png");
        fs::write(&png, b"png").unwrap();
        let stored = fs::canonicalize(&png).unwrap();
        assert!(stored.to_str().unwrap().starts_with(r"\\?\"));

        let shared = without_verbatim(&stored);
        assert!(!shared.to_str().unwrap().starts_with(r"\\"));
        assert_eq!(fs::canonicalize(&shared).unwrap(), stored);
    }

    #[test]
    fn neighbour_images_follow_library_order_and_skip_recordings() {
        let dir = TempDir::new().unwrap();
        let oldest = shoot(dir.path(), 1, (4, 4));
        let middle = shoot(dir.path(), 2, (4, 4));
        let newest = shoot(dir.path(), 4, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        for png in [&oldest, &middle, &newest] {
            library.add_capture(png).unwrap();
        }
        record_gif(dir.path(), "Grab-it 2026-03-07 09-05-03.gif");
        library.rescan(dir.path()).unwrap();
        let canonical = |path: &Path| Some(fs::canonicalize(path).unwrap());

        let newer = |path: &Path| library.neighbour_image(path, Neighbour::Newer).unwrap();
        let older = |path: &Path| library.neighbour_image(path, Neighbour::Older).unwrap();
        assert_eq!(newer(&middle), canonical(&newest));
        assert_eq!(older(&middle), canonical(&oldest));
        assert_eq!(newer(&newest), None);
        assert_eq!(older(&oldest), None);
        assert_eq!(newer(&dir.path().join("elsewhere.png")), None);
    }

    #[test]
    fn neighbour_images_with_the_same_time_are_ordered_by_id() {
        let dir = TempDir::new().unwrap();
        let first = shoot(dir.path(), 1, (4, 4));
        let second = shoot(dir.path(), 2, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let a = library.add_capture(&first).unwrap();
        let b = library.add_capture(&second).unwrap();
        assert!(b.id > a.id);
        library
            .conn
            .execute(
                "UPDATE shots SET captured_at = ?1 WHERE id = ?2",
                params![a.captured_at, b.id],
            )
            .unwrap();

        assert_eq!(
            library.neighbour_image(&first, Neighbour::Newer).unwrap(),
            Some(b.path.clone())
        );
        assert_eq!(
            library.neighbour_image(&second, Neighbour::Older).unwrap(),
            Some(a.path)
        );
    }

    #[test]
    fn migrations_set_the_user_version_and_reopen_cleanly() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("data").join(LIBRARY_FILE);
        let library = Library::open(&db).unwrap();
        assert_eq!(library.schema_version().unwrap(), MIGRATIONS.len() as i64);
        drop(library);
        let again = Library::open(&db).unwrap();
        assert_eq!(again.schema_version().unwrap(), MIGRATIONS.len() as i64);
    }

    fn record_gif(folder: &Path, name: &str) -> PathBuf {
        use image::{Delay, Frame, codecs::gif::GifEncoder};
        let dir = folder.join(RECORDINGS_DIR);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let mut encoder = GifEncoder::new(fs::File::create(&path).unwrap());
        for shade in [40u8, 200] {
            let image = RgbaImage::from_pixel(64, 32, Rgba([shade, 0, 0, 255]));
            let delay = Delay::from_numer_denom_ms(100, 1);
            encoder
                .encode_frame(Frame::from_parts(image, 0, 0, delay))
                .unwrap();
        }
        drop(encoder);
        path
    }

    fn record_mp4(folder: &Path, name: &str) -> PathBuf {
        let dir = folder.join(RECORDINGS_DIR);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, b"not really a video").unwrap();
        fs::write(crate::record::cursor_path(&path), b"{}").unwrap();
        fs::write(crate::recording_editor::edits_path(&path), b"{}").unwrap();
        fs::write(crate::record::sound_path(&path), b"not really sound").unwrap();
        fs::write(crate::transcribe::transcript_path(&path), b"{}").unwrap();
        path
    }

    #[test]
    fn rescan_adds_recordings_which_are_never_read_or_described() {
        let dir = TempDir::new().unwrap();
        shoot(dir.path(), 1, (40, 20));
        let gif = record_gif(dir.path(), "Grab-it 2026-03-07 09-05-02.gif");
        let mp4 = record_mp4(dir.path(), "Grab-it 2026-03-07 09-05-03.mp4");
        fs::write(dir.path().join(RECORDINGS_DIR).join("notes.txt"), b"x").unwrap();
        let mut library = Library::open_in_memory().unwrap();

        let report = library.rescan(dir.path()).unwrap();

        assert_eq!(report.added, 3);
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        let kind = |path: &Path| {
            let path = fs::canonicalize(path).unwrap();
            shots.iter().find(|shot| shot.path == path).unwrap().clone()
        };
        let gif = kind(&gif);
        assert_eq!(gif.kind, ShotKind::Gif);
        assert_eq!((gif.width, gif.height), (64, 32));
        assert!(gif.bytes.unwrap() > 0);
        let mp4 = kind(&mp4);
        assert_eq!(mp4.kind, ShotKind::Video);
        assert_eq!(mp4.bytes, Some(18));
        assert_eq!((mp4.duration_ms, mp4.width), (None, 0));
        let thumbs = fs::canonicalize(dir.path().join(RECORDINGS_DIR))
            .unwrap()
            .join(THUMBS_DIR);
        assert_eq!(
            mp4.thumb_path,
            thumbs.join("Grab-it 2026-03-07 09-05-03.png")
        );

        assert_eq!(library.pending_ocr_count().unwrap(), 1);
        library.requeue_all_ai().unwrap();
        assert_eq!(library.ai_counts().unwrap().total, 1);
        assert!(library.requeue_ai(mp4.id).is_err());
        let job = library.next_for_ocr().unwrap().unwrap();
        assert_eq!(library.get(job.id).unwrap().kind, ShotKind::Image);
        assert_eq!(
            library.text(mp4.id).unwrap(),
            ShotText::Read {
                text: String::new()
            }
        );

        assert!(!library.rescan(dir.path()).unwrap().changed());
    }

    #[test]
    fn a_recording_keeps_the_length_the_recorder_gave() {
        let dir = TempDir::new().unwrap();
        let mp4 = record_mp4(dir.path(), "a.mp4");
        let mut library = Library::open_in_memory().unwrap();

        let shot = library
            .insert(&prepare_recording(&mp4, Some(46_120), None).unwrap())
            .unwrap();
        assert_eq!(shot.duration_ms, Some(46_120));

        let again = library
            .insert(&prepare_recording(&mp4, None, None).unwrap())
            .unwrap();
        assert_eq!((again.id, again.duration_ms), (shot.id, Some(46_120)));
        assert!(prepare_recording(&dir.path().join("x.png"), None, None).is_err());
    }

    #[test]
    fn a_gif_recording_previews_its_first_frame_and_an_mp4_needs_ffmpeg() {
        let dir = TempDir::new().unwrap();
        record_gif(dir.path(), "a.gif");
        record_mp4(dir.path(), "b.mp4");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        let gif = shots
            .iter()
            .find(|shot| shot.kind == ShotKind::Gif)
            .unwrap();
        let mp4 = shots
            .iter()
            .find(|shot| shot.kind == ShotKind::Video)
            .unwrap();

        let png = library.thumbnail(gif.id).unwrap();
        let thumb = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(thumb.dimensions(), (64, 32));
        assert_eq!(thumb.get_pixel(0, 0)[0], 40);

        assert!(matches!(
            library.thumbnail(mp4.id),
            Err(LibraryError::NoPreview)
        ));
    }

    #[test]
    fn deleting_a_recording_removes_its_sidecars_and_thumbnail() {
        let dir = TempDir::new().unwrap();
        let mp4 = record_mp4(dir.path(), "a.mp4");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let shot = library.list(0, MAX_PAGE).unwrap().shots.remove(0);
        fs::create_dir_all(shot.thumb_path.parent().unwrap()).unwrap();
        fs::write(&shot.thumb_path, b"png").unwrap();

        library.delete(shot.id).unwrap();

        assert!(!mp4.exists());
        assert!(!crate::record::cursor_path(&mp4).exists());
        assert!(!crate::recording_editor::edits_path(&mp4).exists());
        assert!(!crate::record::sound_path(&mp4).exists());
        assert!(!crate::transcribe::transcript_path(&mp4).exists());
        assert!(!shot.thumb_path.exists());
        assert_eq!(library.count().unwrap(), 0);
    }

    #[test]
    fn marks_survive_a_drive_that_is_away_when_grab_it_starts() {
        let dir = TempDir::new().unwrap();
        let drive = dir.path().join("Drive");
        let away = dir.path().join("Away");
        let now = dir.path().join("Now");
        let mut library = Library::open_in_memory().unwrap();
        let shot = library
            .add_capture(&shoot(&drive.join("Grab-it"), 1, (4, 4)))
            .unwrap();
        let mp4 = record_mp4(&drive.join("Grab-it"), "a.mp4");
        library.rescan(&drive.join("Grab-it")).unwrap();
        library.set_keep(shot.id, true).unwrap();
        library.set_tags(shot.id, &["bug".into()]).unwrap();
        library.set_notes(shot.id, "login").unwrap();
        library.set_ocr_text(shot.id, "words").unwrap();
        let mp4 = library.id_for_path(&mp4).unwrap().unwrap();
        let before = library.get(shot.id).unwrap();

        fs::rename(&drive, &away).unwrap();
        assert_eq!(library.rescan(&now).unwrap().removed, 2);
        assert_eq!(library.count().unwrap(), 0);
        assert!(matches!(
            library.get(shot.id),
            Err(LibraryError::NotFound(_))
        ));
        assert!(library.sidebar().unwrap().tags.is_empty());
        assert!(library.next_for_ocr().unwrap().is_none());
        assert!(!library.rescan(&now).unwrap().changed());
        let state = LibraryState::new(library);
        assert!(!state.find_returned().unwrap());

        fs::rename(&away, &drive).unwrap();
        assert_eq!(state.rescan(&now, None).unwrap().added, 2);
        assert_eq!(state.lock().get(shot.id).unwrap(), before);
        assert!(state.lock().get(mp4).is_ok());
        assert_eq!(
            state.lock().ocr_text(shot.id).unwrap().as_deref(),
            Some("words")
        );
    }

    #[test]
    fn an_empty_mount_point_keeps_marks_even_with_a_new_captures_folder() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let shot = library.add_capture(&png).unwrap();
        library.set_tags(shot.id, &["bug".into()]).unwrap();
        let away = dir.path().join("away");
        fs::rename(dir.path().join(ORIGINALS_DIR), &away).unwrap();
        fs::create_dir(dir.path().join(ORIGINALS_DIR)).unwrap();
        library.rescan(dir.path()).unwrap();
        assert_eq!(library.count().unwrap(), 0);

        fs::remove_dir(dir.path().join(ORIGINALS_DIR)).unwrap();
        fs::rename(&away, dir.path().join(ORIGINALS_DIR)).unwrap();
        library.rescan(dir.path()).unwrap();
        assert_eq!(library.get(shot.id).unwrap().tags, vec!["bug"]);
    }

    #[test]
    fn nothing_on_a_missing_drive_counts_as_removed() {
        let dir = TempDir::new().unwrap();
        let drive = dir.path().join("Drive");
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(&drive, 1, (4, 4))).unwrap();
        fs::rename(&drive, dir.path().join("Away")).unwrap();

        assert!(library.delete(shot.id).is_err());
        let state = LibraryState::new(library);
        for removal in [
            crate::settings::Removal::Trash,
            crate::settings::Removal::Permanent,
        ] {
            assert!(crate::storage::remove_files(&trashed_files(&shot), removal).is_err());
        }
        assert!(state.trash(shot.id, &crate::storage::remove_files).is_err());
        assert!(state.lock().get(shot.id).is_ok());
    }

    #[test]
    fn a_capture_put_back_from_the_trash_has_its_marks_again() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        library.set_keep(shot.id, true).unwrap();
        library.set_tags(shot.id, &["bug".into()]).unwrap();
        library.set_notes(shot.id, "login").unwrap();
        library.set_ocr_text(shot.id, "a secret").unwrap();
        let state = LibraryState::new(library);
        let bin = dir.path().join("bin.png");
        let remove = |files: &[PathBuf], _: crate::settings::Removal| fs::rename(&files[0], &bin);
        state.trash(shot.id, &remove).unwrap();
        assert_eq!(state.lock().count().unwrap(), 0);
        assert_eq!(state.lock().ocr_text(shot.id).unwrap(), None);
        state.rescan(dir.path(), None).unwrap();
        assert!(!state.find_returned().unwrap());

        fs::rename(&bin, &png).unwrap();
        assert!(state.find_returned().unwrap());
        let back = state.lock().get(shot.id).unwrap();
        assert!(back.keep);
        assert_eq!((back.tags, back.notes), (shot_tags("bug"), "login".into()));
        assert_eq!(state.lock().next_for_ocr().unwrap().unwrap().id, shot.id);
    }

    fn shot_tags(tag: &str) -> Vec<String> {
        vec![tag.to_owned()]
    }

    #[test]
    fn a_new_capture_never_takes_the_marks_of_a_trashed_one() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let other = shoot(dir.path(), 2, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let renamed = library.add_capture(&other).unwrap();
        library.set_keep(shot.id, true).unwrap();
        let bytes = fs::read(&png).unwrap();
        let state = LibraryState::new(library);
        let remove = |files: &[PathBuf], _: crate::settings::Removal| {
            files.iter().try_for_each(|file| remove_if_present(file))
        };
        state.trash(shot.id, &remove).unwrap();
        fs::write(&png, bytes).unwrap();
        let fresh = state.add_capture(&png).unwrap();
        assert!(!fresh.keep);

        state.lock().set_keep(fresh.id, true).unwrap();
        state.trash(fresh.id, &remove).unwrap();
        let stem = png.file_stem().unwrap().to_string_lossy().into_owned();
        let renamed = state.lock().rename(renamed.id, &stem).unwrap();
        assert!(!renamed.keep);
        assert_eq!(state.lock().count().unwrap(), 1);
    }

    #[test]
    fn edits_put_back_after_their_capture_make_its_thumbnail_stale() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let thumb = thumb_path(&png);
        let _ = fs::remove_file(&thumb);
        touch(&png, 1_000);
        ensure_thumbnail(&png, &thumb).unwrap();
        let sidecar = capture::annotations_path(&png);
        fs::write(&sidecar, "{}").unwrap();
        touch(&sidecar, 1_060);
        assert!(edit_state(ShotKind::Image, &png, &thumb).1);
    }

    #[test]
    fn a_library_from_before_missing_files_were_kept_shows_every_capture() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let png = shoot(dir.path(), 1, (40, 20));
        {
            let mut conn = Connection::open(&db).unwrap();
            for (index, sql) in MIGRATIONS.iter().take(6).enumerate() {
                let tx = conn.transaction().unwrap();
                tx.execute_batch(sql).unwrap();
                tx.pragma_update(None, "user_version", index as i64 + 1)
                    .unwrap();
                tx.commit().unwrap();
            }
            conn.execute(
                "INSERT INTO shots (path, thumb_path, captured_at, notes, keep)
                 VALUES (?1, '', 0, 'kept', 1)",
                [path_text(&fs::canonicalize(&png).unwrap())],
            )
            .unwrap();
        }
        let library = Library::open(&db).unwrap();
        let shot = library.list(0, MAX_PAGE).unwrap().shots.remove(0);
        assert!(shot.keep);
        assert_eq!(shot.notes, "kept");
    }

    fn split(source: &str) -> serde_json::Value {
        let clip = |id: &str, start: u32, end: u32| serde_json::json!({ "id": id, "source": source, "startMs": start, "endMs": end });
        serde_json::json!({
            "version": 2,
            "clips": [clip("c1", 0, 900), clip("c2", 2000, 3000)],
            "zooms": [{ "id": "z1", "startMs": 0, "endMs": 500, "scale": 2 }],
        })
    }

    #[test]
    fn a_renamed_recordings_split_edits_name_it() {
        use crate::recording_editor::{read_edits, write_edits};
        let dir = TempDir::new().unwrap();
        let mp4 = record_mp4(dir.path(), "a.mp4");
        let other = record_mp4(dir.path(), "b.mp4");
        write_edits(&mp4, &split("a.mp4")).unwrap();
        write_edits(&other, &split("a.mp4")).unwrap();
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let id = library.id_for_path(&mp4).unwrap().unwrap();

        let renamed = library.rename(id, "Demo").unwrap();

        assert_eq!(read_edits(&renamed.path).unwrap(), Some(split("Demo.mp4")));
        assert_eq!(
            read_edits(&other).unwrap(),
            Some(split("Demo.mp4")),
            "a recording it was joined into follows"
        );
    }

    #[test]
    fn a_duplicates_split_edits_name_the_duplicate() {
        use crate::recording_editor::{read_edits, write_edits};
        let dir = TempDir::new().unwrap();
        let mp4 = record_mp4(dir.path(), "a.mp4");
        write_edits(&mp4, &split("a.mp4")).unwrap();
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let id = library.id_for_path(&mp4).unwrap().unwrap();

        let copy = LibraryState::new(library).duplicate(id).unwrap();

        assert_eq!(read_edits(&copy.path).unwrap(), Some(split("a copy.mp4")));
        assert_eq!(read_edits(&mp4).unwrap(), Some(split("a.mp4")));
    }

    fn recordings_named_demo(folder: &Path) -> (Library, Shot, Shot) {
        record_mp4(folder, "demo.mp4");
        record_gif(folder, "demo.gif");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(folder).unwrap();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        let find = |kind| {
            shots
                .iter()
                .find(|shot| shot.kind == kind)
                .cloned()
                .unwrap()
        };
        let (gif, mp4) = (find(ShotKind::Gif), find(ShotKind::Video));
        (library, gif, mp4)
    }

    fn assert_has_sidecars(video: &Path) {
        for sidecar in [
            crate::record::cursor_path(video),
            crate::recording_editor::edits_path(video),
            crate::record::sound_path(video),
            crate::transcribe::transcript_path(video),
        ] {
            assert!(sidecar.is_file(), "{}", sidecar.display());
        }
    }

    #[test]
    fn removing_or_renaming_a_gif_leaves_a_video_of_the_same_name_its_sidecars() {
        let dir = TempDir::new().unwrap();
        let (mut library, gif, mp4) = recordings_named_demo(dir.path());
        assert!(!trashed_files(&gif).contains(&crate::recording_editor::edits_path(&mp4.path)));
        let moved = library.rename(gif.id, "Other").unwrap();
        assert!(moved.path.is_file());
        assert_has_sidecars(&mp4.path);

        let (mut library, gif, mp4) = recordings_named_demo(dir.path());
        library.delete(gif.id).unwrap();
        assert!(!gif.path.exists());
        assert_has_sidecars(&mp4.path);
    }

    #[test]
    fn a_gif_and_a_video_of_the_same_name_get_their_own_thumbnails() {
        let dir = TempDir::new().unwrap();
        let shared = thumb_path(&dir.path().join(RECORDINGS_DIR).join("demo.mp4"));
        fs::create_dir_all(shared.parent().unwrap()).unwrap();
        fs::write(&shared, b"either").unwrap();
        let (mut library, gif, mp4) = recordings_named_demo(dir.path());
        assert_ne!(gif.thumb_path, mp4.thumb_path);
        assert!(
            !mp4.thumb_path.exists(),
            "the shared picture is drawn again"
        );
        library.thumbnail(gif.id).unwrap();
        assert!(gif.thumb_path.is_file());
        assert!(!mp4.thumb_path.exists());
        assert!(!library.rescan(dir.path()).unwrap().changed());
        assert_eq!(library.get(gif.id).unwrap().thumb_path, gif.thumb_path);
    }

    #[test]
    fn a_gif_and_a_video_cannot_be_given_the_same_name() {
        let dir = TempDir::new().unwrap();
        record_mp4(dir.path(), "a.mp4");
        record_gif(dir.path(), "b.gif");
        record_gif(dir.path(), "a copy.gif");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        let id = |name: &str| shots.iter().find(|shot| shot.file_name == name).unwrap().id;
        for (name, wanted, taken) in [("b.gif", "a", "a.mp4"), ("a.mp4", "b", "b.gif")] {
            assert!(matches!(
                library.rename(id(name), wanted),
                Err(LibraryError::NameTaken(file)) if file == taken
            ));
        }
        let video = id("a.mp4");
        let copy = LibraryState::new(library).duplicate(video).unwrap();
        assert_eq!(copy.file_name, "a copy 2.mp4");
    }

    #[test]
    fn a_library_read_before_word_boxes_keeps_its_text_without_them() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let png = shoot(dir.path(), 1, (40, 20));
        {
            let mut conn = Connection::open(&db).unwrap();
            for (index, sql) in MIGRATIONS.iter().take(5).enumerate() {
                let tx = conn.transaction().unwrap();
                tx.execute_batch(sql).unwrap();
                tx.pragma_update(None, "user_version", index as i64 + 1)
                    .unwrap();
                tx.commit().unwrap();
            }
            conn.execute(
                "INSERT INTO shots (path, thumb_path, captured_at, ocr_text, ocr_state)
                 VALUES (?1, '', 0, 'Read long ago', 1)",
                [path_text(&fs::canonicalize(&png).unwrap())],
            )
            .unwrap();
        }
        let mut library = Library::open(&db).unwrap();
        assert_eq!(library.schema_version().unwrap(), MIGRATIONS.len() as i64);
        let id = library.list(0, MAX_PAGE).unwrap().shots[0].id;
        assert_eq!(
            library.text(id).unwrap(),
            ShotText::Read {
                text: "Read long ago".into()
            }
        );
        assert!(library.next_for_ocr().unwrap().is_none());
        assert_eq!(library.lines(id).unwrap(), None);

        let lines = vec![crate::ocr::tests::line("Read again")];
        library.set_ocr_lines(id, &lines).unwrap();
        assert_eq!(library.lines(id).unwrap(), Some(lines));
    }

    #[test]
    fn ocr_lines_are_stored_with_their_text() {
        use crate::capture::Rect;
        use crate::ocr::{OcrLine, OcrWord};
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library
            .add_capture(&shoot(dir.path(), 1, (200, 60)))
            .unwrap();
        assert_eq!(library.lines(shot.id).unwrap(), None);

        let word = |text: &str, x| OcrWord {
            text: text.into(),
            rect: Rect {
                x,
                y: 10,
                width: 40,
                height: 12,
            },
        };
        let lines = vec![
            OcrLine {
                text: "Invoice 42".into(),
                rect: Rect {
                    x: 5,
                    y: 10,
                    width: 90,
                    height: 12,
                },
                words: vec![word("Invoice", 5), word("42", 55)],
            },
            crate::ocr::tests::line("Due today"),
        ];
        library.set_ocr_lines(shot.id, &lines).unwrap();
        assert_eq!(
            library.text(shot.id).unwrap(),
            ShotText::Read {
                text: "Invoice 42\nDue today".into()
            }
        );
        assert_eq!(library.lines(shot.id).unwrap(), Some(lines));
        assert!(library.next_for_ocr().unwrap().is_none());

        assert!(matches!(
            library.set_ocr_lines(999, &[]),
            Err(LibraryError::NotFound(999))
        ));
        assert!(matches!(
            library.lines(999),
            Err(LibraryError::NotFound(999))
        ));
    }

    #[test]
    fn shots_without_stored_lines_have_none() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let text_only = library
            .add_capture(&shoot(dir.path(), 1, (10, 10)))
            .unwrap();
        let failed = library
            .add_capture(&shoot(dir.path(), 2, (10, 10)))
            .unwrap();
        let gif = record_gif(dir.path(), "Grab-it 2026-03-07 09-05-02.gif");
        let recording = library
            .insert(&prepare_recording(&gif, Some(200), None).unwrap())
            .unwrap();

        library.set_ocr_text(text_only.id, "Typed in").unwrap();
        library.mark_ocr_failed(failed.id).unwrap();
        for id in [text_only.id, failed.id, recording.id] {
            assert_eq!(library.lines(id).unwrap(), None, "shot {id}");
        }
    }

    #[test]
    fn an_older_library_keeps_its_captures_as_images() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let png = shoot(dir.path(), 1, (40, 20));
        {
            let mut conn = Connection::open(&db).unwrap();
            for (index, sql) in MIGRATIONS.iter().take(3).enumerate() {
                let tx = conn.transaction().unwrap();
                tx.execute_batch(sql).unwrap();
                tx.pragma_update(None, "user_version", index as i64 + 1)
                    .unwrap();
                tx.commit().unwrap();
            }
            conn.execute(
                "INSERT INTO shots (path, thumb_path, captured_at) VALUES (?1, '', 0)",
                [path_text(&fs::canonicalize(&png).unwrap())],
            )
            .unwrap();
        }
        let library = Library::open(&db).unwrap();
        let shot = library.list(0, MAX_PAGE).unwrap().shots.remove(0);
        assert_eq!(shot.kind, ShotKind::Image);
        assert_eq!((shot.duration_ms, shot.bytes), (None, None));
    }

    #[test]
    fn a_deleted_captures_id_is_never_given_to_another() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let mut library = Library::open(&db).unwrap();
        let first = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        let deleted = library.add_capture(&shoot(dir.path(), 2, (8, 8))).unwrap();
        library.delete(deleted.id).unwrap();
        let next = library.add_capture(&shoot(dir.path(), 3, (8, 8))).unwrap();
        assert!(next.id > deleted.id);
        assert!(matches!(
            library.set_ai_description(deleted.id, &AiDescription::default(), "test"),
            Err(LibraryError::NotFound(_))
        ));

        library.delete(next.id).unwrap();
        library.delete(first.id).unwrap();
        drop(library);
        let mut library = Library::open(&db).unwrap();
        let last = library.add_capture(&shoot(dir.path(), 4, (8, 8))).unwrap();
        assert!(last.id > next.id);
        assert_eq!(library.add_capture(&last.path).unwrap().id, last.id);
    }

    #[test]
    fn a_library_that_gave_ids_again_keeps_its_captures_and_stops() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let png = canonical(&shoot(dir.path(), 1, (8, 8)));
        {
            let conn = Connection::open(&db).unwrap();
            Library::add_functions(&conn).unwrap();
            for (index, sql) in MIGRATIONS.iter().take(9).enumerate() {
                conn.execute_batch(sql).unwrap();
                conn.pragma_update(None, "user_version", index as i64 + 1)
                    .unwrap();
            }
            conn.execute(
                "INSERT INTO shots (id, path, thumb_path, captured_at, notes, keep, ocr_text, ocr_state)
                 VALUES (41, ?1, '', 0, 'the invoice', 1, 'total due', 1)",
                [path_text(&png)],
            )
            .unwrap();
            conn.execute("INSERT INTO shot_tags VALUES (41, 'tax')", [])
                .unwrap();
        }
        let mut library = Library::open(&db).unwrap();
        let kept = library.get(41).unwrap();
        assert!(has_marks(&kept));
        assert_eq!(library.ocr_text(41).unwrap().as_deref(), Some("total due"));
        library.delete(41).unwrap();
        let next = library.add_capture(&shoot(dir.path(), 2, (8, 8))).unwrap();
        assert_eq!(next.id, 42);
    }

    #[test]
    fn a_capture_with_the_longest_name_keeps_its_edits_when_marked_and_duplicated() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        let longest = (1..=127)
            .rev()
            .find_map(|letters| library.rename(shot.id, &"\u{436}".repeat(letters)).ok())
            .unwrap();
        let edits = serde_json::json!({ "version": 1, "shapes": [] });
        crate::editor::write_annotations(&longest.path, &edits).unwrap();
        remove_if_present(&longest.thumb_path).unwrap();
        ensure_thumbnail(&longest.path, &longest.thumb_path).unwrap();

        let state = LibraryState::new(library);
        for _ in 0..2 {
            let copy = state.duplicate(shot.id).unwrap();
            assert!(copy.file_name.contains(" copy"));
            assert_eq!(
                crate::editor::read_annotations(&copy.path)
                    .unwrap()
                    .as_ref(),
                Some(&edits)
            );
        }
    }

    #[test]
    fn a_duplicate_that_would_lose_its_edits_is_not_made() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        crate::editor::write_annotations(
            &shot.path,
            &serde_json::json!({ "version": 1, "shapes": [] }),
        )
        .unwrap();
        let target = library.copy_target(&shot).unwrap();
        fs::create_dir(capture::annotations_path(&target.path)).unwrap();
        assert!(copy_files(&shot, &target).is_err());
        assert!(!target.path.exists() && !target.thumb_path.exists());
    }

    #[test]
    fn deleting_a_gif_leaves_the_sidecars_of_a_video_with_capitals_in_its_ending() {
        let spelt = in_any_case(Path::new("demo.gif"), "mp4");
        assert_eq!(
            spelt,
            ["demo.mp4", "demo.mP4", "demo.Mp4", "demo.MP4"].map(PathBuf::from)
        );
        for ending in ["MP4", "Mp4"] {
            let dir = TempDir::new().unwrap();
            if ignores_capitals(dir.path()) {
                return;
            }
            let (_, gif, mp4) = recordings_named_demo(dir.path());
            let video = mp4.path.with_extension(ending);
            fs::rename(&mp4.path, &video).unwrap();
            assert_eq!(own_files(&gif), std::slice::from_ref(&gif.thumb_path));
            assert_eq!(loose_files(&gif.path), std::slice::from_ref(&gif.path));
            let mut taken = gif.clone();
            taken.path = gif.path.with_file_name("other.gif");
            assert!(sibling_recording(&gif, None).is_some());
            assert!(sibling_recording(&taken, None).is_none());
        }
    }

    #[test]
    fn a_duplicate_found_half_made_inherits_nothing() {
        let dir = TempDir::new().unwrap();
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let shot = state.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        let first = state.duplicate(shot.id).unwrap();
        star(&mut state.lock(), &first.path);
        state.trash(first.id, &delete_for_good).unwrap();

        let target = state.lock().copy_target(&shot).unwrap();
        assert_eq!(target.path, first.path);
        let prepared = copy_files(&shot, &target).unwrap();
        assert!(state.look_again().unwrap(), "the window got the focus");
        let copy = state.add_copy(&shot, &prepared).unwrap();
        assert!(!copy.keep && copy.tags.is_empty() && copy.notes.is_empty());
        assert_eq!(state.lock().count().unwrap(), 2);
    }

    #[test]
    fn a_duplicate_of_a_capture_changed_elsewhere_has_its_new_picture_and_size() {
        let dir = TempDir::new().unwrap();
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let shot = state.add_capture(&shoot(dir.path(), 1, (40, 20))).unwrap();
        crop_elsewhere(&shot.path, (10, 30), 1_900_000_000);

        let copy = state.duplicate(shot.id).unwrap();
        assert_eq!((copy.width, copy.height), (10, 30));
        let thumb = image::open(&copy.thumb_path).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (10, 30));
        let shot = state.lock().get(shot.id).unwrap();
        assert_eq!((shot.width, shot.height), (10, 30));
    }

    #[cfg(unix)]
    #[test]
    fn a_save_folder_that_cannot_be_written_lists_its_captures_with_pictures() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (600, 300));
        fs::write(dir.path().join(THUMBS_DIR), b"no folder can be made here").unwrap();
        fs::write(png.with_file_name("broken.png"), b"not a picture").unwrap();
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let shot = only_shot(&library);
        assert_eq!((shot.width, shot.height), (600, 300));
        let thumb = image::load_from_memory(&library.thumbnail(shot.id).unwrap()).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (400, 200));
    }

    #[test]
    fn a_capture_deleted_elsewhere_leaves_no_thumbnail_for_a_new_file_of_its_name() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let plain = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        let starred = library.add_capture(&shoot(dir.path(), 2, (8, 8))).unwrap();
        let stays = library.add_capture(&shoot(dir.path(), 3, (8, 8))).unwrap();
        star(&mut library, &starred.path);
        for shot in [&plain, &starred] {
            fs::remove_file(&shot.path).unwrap();
        }
        library.rescan(dir.path()).unwrap();
        assert!(!plain.thumb_path.exists() && !starred.thumb_path.exists());
        assert!(stays.thumb_path.is_file());

        fs::write(&plain.thumb_path, png_bytes((5, 5))).unwrap();
        touch(&plain.thumb_path, 1_000);
        fs::write(&plain.path, png_bytes((30, 10))).unwrap();
        library.rescan(dir.path()).unwrap();
        let thumb = image::open(&plain.thumb_path).unwrap();
        assert_eq!(thumb.width(), 30, "left by an earlier version");
    }

    #[test]
    fn a_folder_of_captures_deleted_elsewhere_leaves_none_of_their_text() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let mut library = Library::open(&db).unwrap();
        let stays = library.add_capture(&shoot(dir.path(), 59, (8, 8))).unwrap();
        library.set_ocr_text(stays.id, "Trombone").unwrap();
        let mut gone = Vec::new();
        for n in 0..=MANY_GONE {
            let png = dir.path().join(format!("gone-{n}.png"));
            fs::write(&png, png_bytes((8, 8))).unwrap();
            let shot = library.add_capture(&png).unwrap();
            library
                .set_ocr_text(shot.id, &format!("Xylophone{n}quartz"))
                .unwrap();
            fs::remove_file(&png).unwrap();
            gone.push(shot.id);
        }
        let report = library.rescan(dir.path()).unwrap();
        assert_eq!(report.removed, gone.len());
        let bytes = fs::read(&db).unwrap().to_ascii_lowercase();
        let holds = |word: &[u8]| bytes.windows(word.len()).any(|found| found == word);
        assert!(holds(b"trombone") && !holds(b"xylophone") && !holds(b"quartz"));
        let wipes: i64 = library
            .conn
            .query_row(
                "SELECT v FROM shots_fts_config WHERE k = 'secure-delete'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(wipes, 1);
    }

    #[test]
    fn what_was_read_from_a_deleted_capture_is_not_left_in_the_database() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let mut library = Library::open(&db).unwrap();
        let holds = |word: &str| {
            let word = word.as_bytes();
            fs::read(&db)
                .unwrap()
                .windows(word.len())
                .any(|bytes| bytes.eq_ignore_ascii_case(word))
        };
        let mut shots = Vec::new();
        for second in 1..=3 {
            let shot = library
                .add_capture(&shoot(dir.path(), second, (8, 8)))
                .unwrap();
            let text = "an ordinary line about the weather\n".repeat(200);
            library
                .set_ocr_text(shot.id, &format!("{text}Xylophone{second}quartz {text}"))
                .unwrap();
            library
                .set_notes(shot.id, &format!("Zeppelin{second}vortex"))
                .unwrap();
            shots.push(shot);
        }
        for word in ["Xylophone2quartz", "Zeppelin2vortex"] {
            assert!(holds(word));
        }
        library.delete(shots[1].id).unwrap();
        for word in [
            "Xylophone2quartz",
            "lophone2qu",
            "Zeppelin2vortex",
            "eppelin2vor",
        ] {
            assert!(!holds(word), "{word}");
        }
        library.trashed(shots[2].id).unwrap();
        assert!(!holds("lophone3qu"));
        assert!(holds("Xylophone1quartz"));
    }

    #[test]
    fn a_thumbnail_an_earlier_version_drew_from_edits_is_drawn_again() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library
            .add_capture(&shoot(dir.path(), 1, (40, 20)))
            .unwrap();
        crate::editor::write_annotations(
            &shot.path,
            &serde_json::json!({ "version": 1, "shapes": [] }),
        )
        .unwrap();
        let edited_at = library.get(shot.id).unwrap().edited_at.unwrap();
        fs::write(&shot.thumb_path, png_bytes((40, 20))).unwrap();
        assert!(library.get(shot.id).unwrap().thumb_stale);

        save_thumbnail(
            &shot.path,
            &png_bytes((40, 20)),
            &shot.thumb_path,
            edited_at,
        )
        .unwrap();
        assert!(!library.get(shot.id).unwrap().thumb_stale);
        image::open(&shot.thumb_path).unwrap();
    }

    #[test]
    fn a_moved_capture_keeps_its_marks_when_others_are_shown_first() {
        let dir = TempDir::new().unwrap();
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let shot = state.add_capture(&shoot(dir.path(), 1, (40, 30))).unwrap();
        star(&mut state.lock(), &shot.path);
        let moved = shot.path.with_file_name("a moved capture.png");
        fs::rename(&shot.path, &moved).unwrap();
        shoot(dir.path(), 2, (8, 8));
        let shown = std::cell::Cell::new(0);
        let report = state
            .rescan_around(dir.path(), None, &|_| false, &|| {
                shown.set(shown.get() + 1);
                let library = state.lock();
                assert!(library.id_for_path(&moved).unwrap().is_none());
            })
            .unwrap();
        assert_eq!((shown.get(), report.added), (1, 2));
        let library = state.lock();
        let id = library.id_for_path(&moved).unwrap().unwrap();
        assert!(library.get(id).unwrap().keep);
    }

    #[test]
    fn captures_found_in_a_folder_show_while_the_rest_are_read() {
        let dir = TempDir::new().unwrap();
        for second in 1..=4 {
            shoot(dir.path(), second, (8, 8));
        }
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let counts = std::cell::RefCell::new(Vec::new());
        let report = state
            .rescan_around(dir.path(), None, &|_| false, &|| {
                counts.borrow_mut().push(state.lock().count().unwrap());
            })
            .unwrap();
        assert_eq!(*counts.borrow(), [1, 2, 3, 4]);
        assert_eq!(report.added, 4);
        assert!(!state.rescan(dir.path(), None).unwrap().changed());
    }

    #[test]
    fn a_full_disk_is_given_as_the_reason_a_capture_is_not_in_the_library() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open(&dir.path().join(LIBRARY_FILE)).unwrap();
        let pages: i64 = library
            .conn
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .unwrap();
        library
            .conn
            .pragma_update_and_check(None, "max_page_count", pages, |_| Ok(()))
            .unwrap();
        let (first, failed) = (1..60)
            .find_map(|second| {
                let png = shoot(dir.path(), second, (8, 8));
                library.add_capture(&png).err().map(|err| (png, err))
            })
            .unwrap();
        assert_eq!(
            not_added(&first, &failed),
            "Not added to the Library: the disk is full. Grab-it tries again when it next starts."
        );
        assert_eq!(
            not_added(&first, &LibraryError::NoThumbnail),
            "Not added to the Library. Grab-it tries again when it next starts."
        );
        library
            .conn
            .pragma_update_and_check(None, "max_page_count", 100_000, |_| Ok(()))
            .unwrap();
        library.rescan(dir.path()).unwrap();
        assert!(library.id_for_path(&first).unwrap().is_some());
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(LIBRARY_FILE);
        let conn = Connection::open(&db).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        drop(conn);
        assert!(matches!(Library::open(&db), Err(LibraryError::TooNew(99))));
    }

    #[test]
    fn adding_a_capture_stores_its_meta_and_a_thumbnail() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (1000, 500));
        let mut library = Library::open_in_memory().unwrap();

        let shot = library.add_capture(&png).unwrap();

        assert_eq!(shot.path, fs::canonicalize(&png).unwrap());
        assert_eq!(shot.app.as_deref(), Some("firefox"));
        assert_eq!(shot.window_title.as_deref(), Some("Docs"));
        assert_eq!(shot.mode.as_deref(), Some("region"));
        assert_eq!((shot.width, shot.height), (1000, 500));
        assert_eq!(shot.captured_at, time(1).timestamp_millis());
        let thumbs = fs::canonicalize(dir.path()).unwrap().join(THUMBS_DIR);
        assert_eq!(shot.thumb_path.parent().unwrap(), thumbs);
        assert_eq!(
            image::image_dimensions(&shot.thumb_path).unwrap(),
            (THUMB_SIZE, 200)
        );
    }

    #[test]
    fn small_captures_keep_their_size_as_thumbnails() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (30, 20));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        assert_eq!(image::image_dimensions(&shot.thumb_path).unwrap(), (30, 20));
    }

    #[test]
    fn adding_the_same_path_twice_keeps_one_row() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (10, 10));
        let mut library = Library::open_in_memory().unwrap();
        let first = library.add_capture(&png).unwrap();
        let indirect = png
            .parent()
            .unwrap()
            .join("..")
            .join(ORIGINALS_DIR)
            .join(png.file_name().unwrap());
        let second = library.add_capture(&indirect).unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(library.count().unwrap(), 1);
    }

    #[test]
    fn a_shots_id_is_found_from_its_path_and_unknown_paths_have_none() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (10, 10));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        assert_eq!(library.id_for_path(&png).unwrap(), Some(shot.id));
        let indirect = png
            .parent()
            .unwrap()
            .join("..")
            .join(ORIGINALS_DIR)
            .join(png.file_name().unwrap());
        assert_eq!(library.id_for_path(&indirect).unwrap(), Some(shot.id));

        let unknown = shoot(dir.path(), 2, (10, 10));
        assert_eq!(library.id_for_path(&unknown).unwrap(), None);
        assert_eq!(
            library
                .id_for_path(&dir.path().join("missing.png"))
                .unwrap(),
            None
        );
    }

    #[test]
    fn a_shots_text_waits_for_ocr_then_is_read_or_failed() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let first = library
            .add_capture(&shoot(dir.path(), 1, (10, 10)))
            .unwrap();
        let second = library
            .add_capture(&shoot(dir.path(), 2, (10, 10)))
            .unwrap();
        assert_eq!(library.text(first.id).unwrap(), ShotText::Waiting);

        library.set_ocr_text(first.id, "Invoice 2026-03").unwrap();
        assert_eq!(
            library.text(first.id).unwrap(),
            ShotText::Read {
                text: "Invoice 2026-03".into()
            }
        );
        library.mark_ocr_failed(second.id).unwrap();
        assert_eq!(library.text(second.id).unwrap(), ShotText::Failed);
        assert!(matches!(
            library.text(999),
            Err(LibraryError::NotFound(999))
        ));

        assert_eq!(
            serde_json::to_value(library.text(first.id).unwrap()).unwrap(),
            serde_json::json!({ "state": "read", "text": "Invoice 2026-03" })
        );
        assert_eq!(
            serde_json::to_value(ShotText::Waiting).unwrap(),
            serde_json::json!({ "state": "waiting" })
        );
    }

    #[test]
    fn a_capture_without_meta_uses_the_image_size() {
        let dir = TempDir::new().unwrap();
        let originals = dir.path().join(ORIGINALS_DIR);
        fs::create_dir_all(&originals).unwrap();
        let png = originals.join("dropped.png");
        RgbaImage::new(7, 5).save(&png).unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        assert_eq!((shot.width, shot.height), (7, 5));
        assert_eq!(shot.app, None);
        assert!(shot.captured_at > 0);
    }

    #[test]
    fn missing_thumbnails_are_regenerated() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (10, 10));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();

        fs::remove_file(&shot.thumb_path).unwrap();
        assert!(!library.thumbnail(shot.id).unwrap().is_empty());
        assert!(shot.thumb_path.is_file());

        fs::remove_file(&shot.thumb_path).unwrap();
        library.rescan(dir.path()).unwrap();
        assert!(shot.thumb_path.is_file());
    }

    #[test]
    fn pages_are_newest_first() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        for second in [3, 1, 2] {
            library
                .add_capture(&shoot(dir.path(), second, (4, 4)))
                .unwrap();
        }
        let page = library.list(0, 2).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(
            page.shots
                .iter()
                .map(|shot| shot.captured_at)
                .collect::<Vec<_>>(),
            vec![time(3).timestamp_millis(), time(2).timestamp_millis()]
        );
        let rest = library.list(2, 2).unwrap();
        assert_eq!(rest.offset, 2);
        assert_eq!(rest.shots.len(), 1);
        assert_eq!(rest.shots[0].captured_at, time(1).timestamp_millis());
    }

    #[test]
    fn tags_are_normalised_and_replaced() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let id = library
            .add_capture(&shoot(dir.path(), 1, (4, 4)))
            .unwrap()
            .id;

        let shot = library
            .set_tags(
                id,
                &[
                    " bug ".into(),
                    "Work".into(),
                    "".into(),
                    "BUG".into(),
                    "  multi   word ".into(),
                ],
            )
            .unwrap();
        assert_eq!(shot.tags, vec!["bug", "multi word", "Work"]);

        let shot = library.set_tags(id, &["done".into()]).unwrap();
        assert_eq!(shot.tags, vec!["done"]);
        assert_eq!(library.list(0, 10).unwrap().shots[0].tags, vec!["done"]);
        assert!(matches!(
            library.set_tags(id + 100, &[]),
            Err(LibraryError::NotFound(_))
        ));
    }

    #[test]
    fn notes_are_saved() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let id = library
            .add_capture(&shoot(dir.path(), 1, (4, 4)))
            .unwrap()
            .id;
        assert_eq!(
            library.set_notes(id, "login bug").unwrap().notes,
            "login bug"
        );
        assert_eq!(library.get(id).unwrap().notes, "login bug");
        assert!(matches!(
            library.set_notes(id + 1, "x"),
            Err(LibraryError::NotFound(_))
        ));
    }

    #[test]
    fn delete_removes_the_png_sidecars_thumbnail_and_row() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        fs::write(
            capture::annotations_path(&png),
            r#"{"version":1,"shapes":[]}"#,
        )
        .unwrap();
        library.set_tags(shot.id, &["x".into()]).unwrap();
        let assets = capture::assets_dir(&png);
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("added-1772866801123.png"), b"png").unwrap();

        library.delete(shot.id).unwrap();

        assert!(!png.exists());
        assert!(!assets.exists());
        assert!(!capture::meta_path(&png).exists());
        assert!(!capture::annotations_path(&png).exists());
        assert!(!shot.thumb_path.exists());
        assert_eq!(library.count().unwrap(), 0);
        assert!(matches!(
            library.delete(shot.id),
            Err(LibraryError::NotFound(_))
        ));
    }

    #[test]
    fn rescan_adds_new_files_and_drops_rows_whose_file_is_gone() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let kept = shoot(dir.path(), 1, (4, 4));
        let gone = shoot(dir.path(), 2, (4, 4));
        fs::write(dir.path().join(ORIGINALS_DIR).join("notes.txt"), "x").unwrap();

        let report = library.rescan(dir.path()).unwrap();
        assert_eq!(
            report,
            RescanReport {
                added: 2,
                removed: 0,
                refreshed: 0,
            }
        );

        fs::remove_file(&gone).unwrap();
        let fresh = shoot(dir.path(), 3, (4, 4));
        let report = library.rescan(dir.path()).unwrap();
        assert_eq!(
            report,
            RescanReport {
                added: 1,
                removed: 1,
                refreshed: 0,
            }
        );

        let mut expected = vec![
            fresh.file_name().unwrap().to_string_lossy().into_owned(),
            kept.file_name().unwrap().to_string_lossy().into_owned(),
        ];
        expected.sort_by(|a, b| b.cmp(a));
        assert_eq!(names(&library), expected);

        assert!(!library.rescan(dir.path()).unwrap().changed());
    }

    #[test]
    fn rescan_mixes_flat_and_monthly_media_with_distinct_thumbnails() {
        let dir = TempDir::new().unwrap();
        let folder = dir.path();
        let flat = shoot(folder, 1, (4, 4));
        let flat_legacy = flat.with_file_name("Grab-it 2026-03-07 09-05-01.png");
        fs::rename(capture::meta_path(&flat), capture::meta_path(&flat_legacy)).unwrap();
        fs::rename(&flat, &flat_legacy).unwrap();

        let destination = crate::media::SaveDestination {
            folder: folder.to_owned(),
            layout: crate::settings::SaveLayout {
                by_month: true,
                include_app_name: true,
            },
        };
        let date = Local.with_ymd_and_hms(2026, 4, 9, 12, 30, 0).unwrap();
        let image = RgbaImage::from_pixel(2, 3, Rgba([200, 100, 50, 255]));
        let newer = save_capture(
            &destination,
            &image,
            CaptureMode::Window,
            &Foreground {
                app: Some("Firefox".into()),
                window_title: None,
            },
            None,
            date,
        )
        .unwrap();

        let pictures = folder.join(ORIGINALS_DIR);
        for child in ["2026-03", "2026-13", "2026-04/nested"] {
            fs::create_dir_all(pictures.join(child)).unwrap();
            fs::copy(
                &flat_legacy,
                pictures.join(child).join(flat_legacy.file_name().unwrap()),
            )
            .unwrap();
        }
        let march_image = pictures
            .join("2026-03")
            .join(flat_legacy.file_name().unwrap());
        fs::copy(
            capture::meta_path(&flat_legacy),
            capture::meta_path(&march_image),
        )
        .unwrap();

        let video = record_mp4(folder, "same.mp4");
        let month_video = video.with_file_name("2026-04").join("same.mp4");
        fs::create_dir_all(month_video.parent().unwrap()).unwrap();
        fs::copy(&video, &month_video).unwrap();
        let gif = record_gif(folder, "motion.gif");
        let month_gif = gif.with_file_name("2026-04").join("motion.gif");
        fs::rename(&gif, &month_gif).unwrap();
        fs::File::create(video.with_file_name("reserved.mp4")).unwrap();

        let mut library = Library::open_in_memory().unwrap();
        assert_eq!(library.rescan(folder).unwrap().added, 6);
        let by_path = |path: &Path| {
            library
                .get(library.id_for_path(path).unwrap().unwrap())
                .unwrap()
        };
        let legacy = by_path(&flat_legacy);
        let month = by_path(&march_image);
        assert_eq!(legacy.file_name, month.file_name);
        assert_ne!(legacy.thumb_path, month.thumb_path);
        assert!(legacy.thumb_path.is_file() && month.thumb_path.is_file());
        let newer = by_path(&newer.path);
        assert_eq!(newer.app.as_deref(), Some("Firefox"));
        assert!(newer.captured_at > legacy.captured_at);
        assert_eq!(by_path(&month_gif).kind, ShotKind::Gif);
        assert_ne!(by_path(&video).thumb_path, by_path(&month_video).thumb_path);
        assert!(!library.rescan(folder).unwrap().changed());
    }

    #[test]
    fn a_capture_records_its_pngs_size() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (40, 20));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        assert_eq!(shot.bytes, Some(fs::metadata(&png).unwrap().len()));
        assert!(shot.bytes.unwrap() > 0);
    }

    fn crop_elsewhere(png: &Path, size: (u32, u32), modified: u64) {
        RgbaImage::from_pixel(size.0, size.1, Rgba([200, 0, 0, 255]))
            .save(png)
            .unwrap();
        touch(png, modified);
    }

    #[test]
    fn a_capture_changed_in_another_app_is_read_again() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (40, 30));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        library.set_notes(shot.id, "mine").unwrap();
        library.set_ocr_text(shot.id, "secret").unwrap();
        library
            .conn
            .execute(
                "UPDATE shots SET ocr_words = '[]', ai_state = 1, ai_description = 'A login'",
                [],
            )
            .unwrap();
        assert!(!library.rescan(dir.path()).unwrap().changed());

        crop_elsewhere(&png, (20, 10), 4_000_000_000);
        assert_eq!(library.rescan(dir.path()).unwrap().refreshed, 1);
        let read = library.get(shot.id).unwrap();
        assert_eq!((read.width, read.height), (20, 10));
        assert_eq!(read.bytes, Some(fs::metadata(&png).unwrap().len()));
        assert_eq!(read.captured_at, shot.captured_at);
        assert_eq!(read.notes, "mine");
        assert!(read.ai_waiting);
        assert_eq!(library.text(shot.id).unwrap(), ShotText::Waiting);
        assert_eq!(library.lines(shot.id).unwrap(), None);
        let thumb = image::open(&shot.thumb_path).unwrap().into_rgba8();
        assert_eq!(thumb.dimensions(), (20, 10));
        assert!(!library.rescan(dir.path()).unwrap().changed());
    }

    #[test]
    fn a_changed_capture_with_edits_has_its_thumbnail_drawn_again() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (40, 30));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        fs::write(
            capture::annotations_path(&png),
            r#"{"version":1,"shapes":[]}"#,
        )
        .unwrap();
        let edited_at = library.get(shot.id).unwrap().edited_at.unwrap();
        save_thumbnail(&png, &png_bytes((40, 30)), &shot.thumb_path, edited_at).unwrap();
        assert!(!library.get(shot.id).unwrap().thumb_stale);
        crop_elsewhere(&png, (20, 10), 4_000_000_000);
        library.rescan(dir.path()).unwrap();
        assert!(library.get(shot.id).unwrap().thumb_stale);
    }

    #[test]
    fn a_new_date_alone_is_noted_without_asking_the_ai_again() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (40, 30));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        library
            .conn
            .execute("UPDATE shots SET ai_state = 1, modified_at = NULL", [])
            .unwrap();
        assert!(!library.rescan(dir.path()).unwrap().changed());
        assert_eq!(
            library.known().unwrap()[0].modified_at,
            modified_at(&shot.path)
        );

        library.set_ocr_text(shot.id, "invoice").unwrap();
        library
            .conn
            .execute("UPDATE shots SET ocr_words = '[]'", [])
            .unwrap();
        touch(&png, 4_000_000_000);
        assert_eq!(library.rescan(dir.path()).unwrap().refreshed, 1);
        assert!(!library.get(shot.id).unwrap().ai_waiting);
        let found = |library: &Library| {
            let query = crate::search::SearchQuery {
                text: "invoice".into(),
                ..Default::default()
            };
            library.search(&query, 0, 10).unwrap().total
        };
        assert_eq!(found(&library), 1);
        assert_eq!(library.lines(shot.id).unwrap(), None);
        assert_eq!(library.pending_ocr_count().unwrap(), 1);

        crop_elsewhere(&png, (20, 10), 4_000_000_100);
        library.rescan(dir.path()).unwrap();
        assert_eq!(found(&library), 0);
    }

    #[test]
    fn a_capture_being_written_elsewhere_keeps_what_is_known_until_it_can_be_read() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (40, 30));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        library.set_ocr_text(shot.id, "kept").unwrap();
        fs::write(&png, b"half a file").unwrap();
        assert!(!library.rescan(dir.path()).unwrap().changed());
        assert_eq!(
            library.text(shot.id).unwrap(),
            ShotText::Read {
                text: "kept".into()
            }
        );
        assert!(shot.thumb_path.is_file());
    }

    #[test]
    fn the_newest_image_is_the_newest_one_still_there() {
        let dir = TempDir::new().unwrap();
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        assert_eq!(state.newest_image().unwrap(), None);
        let older = state.add_capture(&shoot(dir.path(), 1, (4, 4))).unwrap();
        let newer = state.add_capture(&shoot(dir.path(), 2, (4, 4))).unwrap();
        assert_eq!(state.newest_image().unwrap(), Some(newer.path.clone()));
        fs::remove_file(&newer.path).unwrap();
        assert_eq!(state.newest_image().unwrap(), Some(older.path));
    }

    #[test]
    fn a_capture_opened_in_another_app_is_checked_when_the_window_is_back() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (40, 30));
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let shot = state.add_capture(&png).unwrap();
        crop_elsewhere(&png, (20, 10), 4_000_000_000);
        assert!(!state.find_changed().unwrap());
        state.handed_out(shot.id);
        assert!(state.find_changed().unwrap());
        assert_eq!(state.lock().get(shot.id).unwrap().width, 20);
        assert!(!state.find_changed().unwrap());

        crop_elsewhere(&png, (10, 5), 4_000_000_100);
        assert!(state.find_changed().unwrap());
    }

    #[test]
    fn a_capture_opened_in_another_app_is_not_watched_for_ever() {
        let dir = TempDir::new().unwrap();
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let kept = state.add_capture(&shoot(dir.path(), 1, (4, 4))).unwrap();
        let gone = state.add_capture(&shoot(dir.path(), 2, (4, 4))).unwrap();
        record_gif(dir.path(), "clip.gif");
        state.rescan(dir.path(), None).unwrap();
        let clip = state.lock().list(0, MAX_PAGE).unwrap().shots;
        let clip = clip.iter().find(|shot| shot.kind.is_recording()).unwrap();
        for id in [kept.id, gone.id, clip.id] {
            state.handed_out(id);
        }
        state.lock().delete(gone.id).unwrap();

        state.find_changed().unwrap();
        let watched: Vec<i64> = state.handed_out_ids().keys().copied().collect();
        assert_eq!(watched, vec![kept.id]);

        let png = &kept.path;
        crop_elsewhere(png, (3, 2), 4_000_000_000);
        assert!(
            state
                .find_changed_at(Instant::now() + HANDED_OUT_FOR)
                .unwrap()
        );
        assert!(state.handed_out_ids().is_empty());
    }

    #[test]
    fn rescan_fills_in_the_size_of_captures_stored_without_one() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (40, 20));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        library.set_tags(shot.id, &["keep".into()]).unwrap();
        library
            .conn
            .execute("UPDATE shots SET bytes = NULL WHERE id = ?1", [shot.id])
            .unwrap();
        assert_eq!(library.get(shot.id).unwrap().bytes, None);

        assert_eq!(
            library.rescan(dir.path()).unwrap(),
            RescanReport {
                added: 0,
                removed: 0,
                refreshed: 1,
            }
        );
        let refreshed = library.get(shot.id).unwrap();
        assert_eq!(refreshed.bytes, Some(fs::metadata(&png).unwrap().len()));
        assert_eq!(refreshed.tags, vec!["keep"]);
        assert!(!library.rescan(dir.path()).unwrap().changed());
    }

    #[test]
    fn rescan_fills_in_a_recordings_missing_size_without_ffmpeg() {
        let dir = TempDir::new().unwrap();
        let gif = record_gif(dir.path(), "Grab-it 1.gif");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        library
            .conn
            .execute("UPDATE shots SET bytes = NULL", [])
            .unwrap();

        assert_eq!(library.rescan(dir.path()).unwrap().refreshed, 1);
        let shot = library.list(0, 1).unwrap().shots.remove(0);
        assert_eq!(shot.bytes, Some(fs::metadata(&gif).unwrap().len()));
    }

    #[test]
    fn rescan_of_a_missing_folder_is_empty() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let report = library.rescan(&dir.path().join("nope")).unwrap();
        assert_eq!(report, RescanReport::default());
    }

    #[test]
    fn changing_the_save_folder_keeps_old_captures_and_switching_back_adds_no_duplicates() {
        let dir = TempDir::new().unwrap();
        let first = dir.path().join("First");
        let second = dir.path().join("Second");
        let db = dir.path().join(LIBRARY_FILE);

        let mut library = Library::open(&db).unwrap();
        let old = shoot(&first, 1, (4, 4));
        library.add_capture(&old).unwrap();
        library.rescan(&first).unwrap();
        let old_id = library.list(0, 1).unwrap().shots[0].id;
        library.set_tags(old_id, &["old".into()]).unwrap();
        assert_eq!(library.count().unwrap(), 1);

        library.rescan(&second).unwrap();
        let new = shoot(&second, 2, (4, 4));
        library.add_capture(&new).unwrap();
        assert_eq!(library.count().unwrap(), 2);
        assert!(old.is_file());
        drop(library);

        let mut library = Library::open(&db).unwrap();
        assert_eq!(library.rescan(&second).unwrap(), RescanReport::default());
        assert_eq!(library.rescan(&first).unwrap(), RescanReport::default());
        assert_eq!(library.count().unwrap(), 2);
        let shots = library.list(0, 10).unwrap().shots;
        assert_eq!(shots[1].tags, vec!["old"]);
        assert!(
            shots[0]
                .thumb_path
                .starts_with(fs::canonicalize(&second).unwrap())
        );
        assert!(
            shots[1]
                .thumb_path
                .starts_with(fs::canonicalize(&first).unwrap())
        );

        fs::remove_file(&old).unwrap();
        assert_eq!(
            library.rescan(&second).unwrap(),
            RescanReport {
                added: 0,
                removed: 1,
                refreshed: 0,
            }
        );
        assert_eq!(
            names(&library),
            vec![new.file_name().unwrap().to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn a_capture_recorded_while_files_are_scanned_is_not_added_twice() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();

        let known = library.known().unwrap();
        let scan = scan_files(&known, dir.path(), None).unwrap();
        assert_eq!(scan.new.len(), 1);
        library.add_capture(&png).unwrap();

        assert_eq!(library.apply(&scan).unwrap(), RescanReport::default());
        assert_eq!(library.count().unwrap(), 1);
    }

    #[test]
    fn an_export_cut_off_by_quitting_is_never_listed_and_is_removed_later() {
        let dir = TempDir::new().unwrap();
        let month = dir.path().join(RECORDINGS_DIR).join("2026-11");
        fs::create_dir_all(&month).unwrap();
        let finished = month.join("clip (edited).mp4");
        let exporting = month.join("clip (edited).exporting.mp4");
        let muxing = month.join("clip.muxing.mp4");
        for path in [&finished, &exporting, &muxing] {
            fs::write(path, b"video").unwrap();
        }
        let scan = scan_files(&[], dir.path(), None).unwrap();
        assert_eq!(
            scan.new.iter().map(|shot| &shot.path).collect::<Vec<_>>(),
            [&canonical(&finished)]
        );

        let now = SystemTime::now();
        remove_unfinished(dir.path(), &[], now);
        assert!(exporting.exists() && muxing.exists());
        remove_unfinished(dir.path(), &[], now + ABANDONED_AFTER * 2);
        assert!(!exporting.exists() && !muxing.exists());
        assert!(finished.exists());
    }

    #[test]
    fn a_recording_named_like_an_unfinished_one_is_never_removed() {
        let dir = TempDir::new().unwrap();
        let recordings = dir.path().join(RECORDINGS_DIR);
        fs::create_dir_all(&recordings).unwrap();
        let listed = recordings.join("listed.exporting.mp4");
        let edited = recordings.join("edited.muxing.mp4");
        for path in [&listed, &edited] {
            fs::write(path, b"video").unwrap();
        }
        fs::write(crate::recording_editor::edits_path(&edited), b"{}").unwrap();
        let known = [KnownShot {
            id: 1,
            path: canonical(&listed),
            thumb_path: PathBuf::new(),
            kind: ShotKind::Video,
            has_duration: true,
            bytes: Some(5),
            missing: false,
            modified_at: None,
            captured_at: 0,
            has_mode: false,
            width: 0,
            height: 0,
        }];

        let scan = scan_files(&[], dir.path(), None).unwrap();
        assert_eq!(
            scan.new.iter().map(|shot| &shot.path).collect::<Vec<_>>(),
            [&canonical(&edited)]
        );
        remove_unfinished(dir.path(), &known, SystemTime::now() + ABANDONED_AFTER * 2);
        assert!(listed.exists() && edited.exists());

        for name in ["talk.exporting", "talk.muxing", "talk.muxing.mp4"] {
            assert!(matches!(
                renamed_file_name(&edited, name),
                Err(LibraryError::BadName(_))
            ));
        }
        assert_eq!(
            renamed_file_name(&edited, "exporting").unwrap(),
            "exporting.mp4"
        );
    }

    #[test]
    fn a_file_restored_while_files_are_scanned_keeps_its_row() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        library.set_tags(shot.id, &["keep".into()]).unwrap();

        let bytes = fs::read(&png).unwrap();
        fs::remove_file(&png).unwrap();
        let scan = scan_files(&library.known().unwrap(), dir.path(), None).unwrap();
        assert_eq!(scan.gone, vec![shot.id]);
        fs::write(&png, bytes).unwrap();

        assert_eq!(library.apply(&scan).unwrap(), RescanReport::default());
        assert_eq!(library.get(shot.id).unwrap().tags, vec!["keep"]);
    }

    #[test]
    fn scanning_files_needs_no_library_and_makes_thumbnails() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (800, 400));
        let scan = scan_files(&[], dir.path(), None).unwrap();
        assert_eq!(scan.gone, Vec::<i64>::new());
        assert_eq!(scan.new.len(), 1);
        let shot = &scan.new[0];
        assert_eq!(shot.path, fs::canonicalize(&png).unwrap());
        assert_eq!((shot.width, shot.height), (800, 400));
        assert_eq!(
            image::image_dimensions(&shot.thumb_path).unwrap(),
            (THUMB_SIZE, 200)
        );
        let leftovers: Vec<_> = fs::read_dir(shot.thumb_path.parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn the_shared_state_rescans_records_and_serves_thumbnails() {
        let dir = TempDir::new().unwrap();
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        shoot(dir.path(), 1, (4, 4));
        assert_eq!(
            state.rescan(dir.path(), None).unwrap(),
            RescanReport {
                added: 1,
                removed: 0,
                refreshed: 0,
            }
        );
        let fresh = state.add_capture(&shoot(dir.path(), 2, (4, 4))).unwrap();
        assert_eq!(
            state.rescan(dir.path(), None).unwrap(),
            RescanReport::default()
        );
        assert_eq!(state.lock().count().unwrap(), 2);

        fs::remove_file(&fresh.thumb_path).unwrap();
        assert!(!state.thumbnail(fresh.id, None).unwrap().is_empty());
        assert!(fresh.thumb_path.is_file());
    }

    fn star(library: &mut Library, path: &Path) -> Shot {
        let id = library.id_for_path(path).unwrap().unwrap();
        library.set_notes(id, "the invoice").unwrap();
        library.set_tags(id, &["tax".into()]).unwrap();
        library.set_keep(id, true).unwrap()
    }

    fn has_marks(shot: &Shot) -> bool {
        shot.keep && shot.notes == "the invoice" && shot.tags == ["tax"]
    }

    fn only_shot(library: &Library) -> Shot {
        let mut shots = library.list(0, MAX_PAGE).unwrap().shots;
        assert_eq!(shots.len(), 1, "{shots:#?}");
        shots.remove(0)
    }

    fn ignores_capitals(dir: &Path) -> bool {
        let probe = dir.join("Probe");
        fs::write(&probe, b"").unwrap();
        let ignores = dir.join("probe").exists();
        fs::remove_file(probe).unwrap();
        ignores
    }

    #[test]
    fn a_file_renamed_by_capitals_or_accents_alone_keeps_one_row() {
        for (from, to) in [
            ("Invoice", "invoice"),
            ("Caf\u{e9}", "Cafe\u{301}"),
            ("R\u{c9}SUM\u{c9}", "r\u{e9}sume\u{301}"),
        ] {
            let dir = TempDir::new().unwrap();
            let mut library = Library::open_in_memory().unwrap();
            let shot = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
            let named = library.rename(shot.id, from).unwrap();
            star(&mut library, &named.path);
            let target = named.path.with_file_name(format!("{to}.png"));
            fs::rename(&named.path, &target).unwrap();

            assert!(library.rescan(dir.path()).unwrap().changed());
            let shot = only_shot(&library);
            assert!(has_marks(&shot), "{from} to {to}: {shot:?}");
            assert_eq!(shot.file_name, format!("{to}.png"));
            assert!(shot.path.is_file());
            assert!(!library.rescan(dir.path()).unwrap().changed());
        }
    }

    #[test]
    fn a_save_folder_renamed_by_capitals_or_accents_alone_keeps_its_rows() {
        for (from, to) in [("Grab-it", "grab-it"), ("Caf\u{e9}", "Cafe\u{301}")] {
            let dir = TempDir::new().unwrap();
            let (before, after) = (dir.path().join(from), dir.path().join(to));
            let mut library = Library::open_in_memory().unwrap();
            let png = library.add_capture(&shoot(&before, 1, (8, 8))).unwrap();
            let gif = record_gif(&before, "demo.gif");
            library.rescan(&before).unwrap();
            star(&mut library, &png.path);
            star(&mut library, &gif);
            fs::rename(&before, &after).unwrap();

            library.rescan(&after).unwrap();
            let shots = library.list(0, MAX_PAGE).unwrap().shots;
            assert_eq!(shots.len(), 2, "{shots:#?}");
            assert!(shots.iter().all(has_marks));
            let real = fs::canonicalize(&after).unwrap();
            assert!(shots.iter().all(|shot| shot.path.starts_with(&real)));
        }
    }

    #[test]
    fn a_file_an_earlier_version_listed_twice_is_listed_once_with_every_mark() {
        let dir = TempDir::new().unwrap();
        if !ignores_capitals(dir.path()) {
            return;
        }
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        let shot = library.rename(shot.id, "invoice").unwrap();
        library.set_tags(shot.id, &["new".into()]).unwrap();
        library.set_notes(shot.id, "seen twice").unwrap();
        let mut twin = prepare_capture(&shot.path).unwrap();
        twin.path = shot.path.with_file_name("Invoice.png");
        let twin = insert_prepared(&library.conn, &twin).unwrap();
        library.set_tags(twin, &["tax".into()]).unwrap();
        library.set_notes(twin, "the invoice").unwrap();
        library.set_keep(twin, true).unwrap();
        assert_eq!(library.count().unwrap(), 2);

        library.rescan(dir.path()).unwrap();
        let left = only_shot(&library);
        assert_eq!(left.id, shot.id);
        assert!(left.keep);
        assert_eq!(left.tags, ["new", "tax"]);
        assert_eq!(left.notes, "seen twice\nthe invoice");
    }

    #[test]
    fn a_trashed_captures_name_taken_in_other_capitals_does_not_bring_it_back() {
        let dir = TempDir::new().unwrap();
        let state = LibraryState::new(Library::open_in_memory().unwrap());
        let trashed = state.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        let trashed = state.lock().rename(trashed.id, "Demo").unwrap();
        star(&mut state.lock(), &trashed.path);
        state.trash(trashed.id, &delete_for_good).unwrap();

        let other = state.add_capture(&shoot(dir.path(), 2, (9, 9))).unwrap();
        state.lock().rename(other.id, "demo").unwrap();
        state.look_again().unwrap();
        state.rescan(dir.path(), None).unwrap();
        let shot = only_shot(&state.lock());
        assert_eq!(shot.id, other.id);
        assert!(!shot.keep && shot.tags.is_empty() && shot.notes.is_empty());
    }

    fn delete_for_good(files: &[PathBuf], _: crate::settings::Removal) -> io::Result<()> {
        crate::storage::remove_files(files, crate::settings::Removal::Permanent)
    }

    #[cfg(unix)]
    fn linked_picture(dir: &Path) -> (PathBuf, PathBuf) {
        let elsewhere = dir.join("Pictures");
        fs::create_dir_all(&elsewhere).unwrap();
        let picture = fs::canonicalize(&elsewhere).unwrap().join("holiday.png");
        fs::write(&picture, png_bytes((8, 8))).unwrap();
        let originals = dir.join("Grab-it").join(ORIGINALS_DIR);
        fs::create_dir_all(&originals).unwrap();
        let link = fs::canonicalize(&originals).unwrap().join("linked.png");
        std::os::unix::fs::symlink(&picture, &link).unwrap();
        (picture, link)
    }

    #[cfg(unix)]
    #[test]
    fn removing_or_renaming_a_link_leaves_the_file_it_points_to() {
        for trash in [false, true] {
            let dir = TempDir::new().unwrap();
            let (picture, link) = linked_picture(dir.path());
            let state = LibraryState::new(Library::open_in_memory().unwrap());
            state.rescan(&dir.path().join("Grab-it"), None).unwrap();
            let shot = only_shot(&state.lock());
            assert_eq!(shot.path, link);
            assert_eq!(
                state.lock().id_for_path(&link).unwrap(),
                Some(shot.id),
                "found by its own path"
            );
            let shot = state.lock().rename(shot.id, "beach").unwrap();
            assert!(picture.is_file());
            assert!(shot.path.is_symlink() && !link.is_symlink());

            crate::editor::write_annotations(
                &shot.path,
                &serde_json::json!({ "version": 1, "shapes": [] }),
            )
            .unwrap();
            if trash {
                state.trash(shot.id, &delete_for_good).unwrap();
            } else {
                state.lock().delete(shot.id).unwrap();
            }
            assert!(!shot.path.is_symlink());
            assert_eq!(fs::read(&picture).unwrap(), png_bytes((8, 8)));
            assert_eq!(fs::read_dir(picture.parent().unwrap()).unwrap().count(), 1);
            assert_eq!(state.lock().count().unwrap(), 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_an_earlier_version_listed_keeps_its_marks_and_edits_at_the_link() {
        let dir = TempDir::new().unwrap();
        let (picture, link) = linked_picture(dir.path());
        let mut library = Library::open_in_memory().unwrap();
        let known = library.add_capture(&picture).unwrap();
        star(&mut library, &picture);
        library.set_ocr_text(known.id, "the sea").unwrap();
        let edits = serde_json::json!({ "version": 1, "shapes": [] });
        crate::editor::write_annotations(&picture, &edits).unwrap();
        let assets = capture::assets_dir(&picture);
        fs::write(&assets, b"not a folder").unwrap();
        library.rescan(&dir.path().join("Grab-it")).unwrap();
        assert_eq!(only_shot(&library).path, picture, "its edits come first");
        fs::remove_file(&assets).unwrap();
        fs::create_dir(&assets).unwrap();
        fs::write(assets.join("logo.png"), b"logo").unwrap();

        library.rescan(&dir.path().join("Grab-it")).unwrap();
        let shot = only_shot(&library);
        assert_eq!((shot.id, &shot.path), (known.id, &link));
        assert!(has_marks(&shot));
        assert_eq!(
            library.ocr_text(shot.id).unwrap().as_deref(),
            Some("the sea")
        );
        assert_eq!(crate::editor::read_annotations(&link).unwrap(), Some(edits));
        assert!(capture::assets_dir(&link).join("logo.png").is_file());
        assert!(
            !library
                .rescan(&dir.path().join("Grab-it"))
                .unwrap()
                .changed()
        );

        library.delete(shot.id).unwrap();
        assert!(!link.is_symlink());
        assert!(picture.is_file());
        assert!(capture::annotations_path(&picture).is_file());
        assert!(assets.join("logo.png").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_capture_the_library_lists_is_not_listed_again() {
        let dir = TempDir::new().unwrap();
        let (old, new) = (dir.path().join("Old"), dir.path().join("New"));
        let mut library = Library::open_in_memory().unwrap();
        let earlier = library.add_capture(&shoot(&old, 1, (8, 8))).unwrap();
        let own = library.add_capture(&shoot(&new, 2, (8, 8))).unwrap();
        for (shot, name) in [(&earlier, "a.png"), (&own, "b.png")] {
            let link = own.path.with_file_name(name);
            std::os::unix::fs::symlink(&shot.path, link).unwrap();
        }
        library.rescan(&new).unwrap();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        let paths: Vec<&Path> = shots.iter().map(|shot| shot.path.as_path()).collect();
        assert_eq!(paths, [own.path.as_path(), earlier.path.as_path()]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_renamed_by_capitals_alone_keeps_one_row() {
        let dir = TempDir::new().unwrap();
        let (_, link) = linked_picture(dir.path());
        let folder = dir.path().join("Grab-it");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(&folder).unwrap();
        star(&mut library, &link);
        fs::rename(&link, link.with_file_name("Linked.png")).unwrap();
        library.rescan(&folder).unwrap();
        let shot = only_shot(&library);
        assert_eq!(shot.file_name, "Linked.png");
        assert!(has_marks(&shot));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_moved_away_behind_a_link_keeps_its_rows() {
        let dir = TempDir::new().unwrap();
        let (before, after) = (dir.path().join("Grab-it"), dir.path().join("Disk"));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(&before, 1, (8, 8))).unwrap();
        star(&mut library, &shot.path);
        fs::rename(&before, &after).unwrap();
        std::os::unix::fs::symlink(&after, &before).unwrap();

        library.rescan(&before).unwrap();
        assert!(has_marks(&only_shot(&library)));
    }

    #[test]
    fn a_moved_save_folder_keeps_marks_text_and_descriptions() {
        for dated in [true, false] {
            let dir = TempDir::new().unwrap();
            let (before, after) = (
                dir.path().join("Grab-it"),
                dir.path().join("Backup").join("Grab-it"),
            );
            let mut library = Library::open_in_memory().unwrap();
            let png = library.add_capture(&shoot(&before, 1, (8, 8))).unwrap();
            let plain = library.add_capture(&shoot(&before, 2, (8, 8))).unwrap();
            let gif = record_gif(&before, "demo.gif");
            let mp4 = record_mp4(&before, "talk.mp4");
            library.rescan(&before).unwrap();
            for path in [&png.path, &gif, &mp4] {
                star(&mut library, path);
            }
            library.set_ocr_text(plain.id, "total 42").unwrap();
            let description = AiDescription {
                description: "A receipt.".into(),
                category: "receipt".into(),
                tags: vec!["paper".into()],
            };
            library
                .set_ai_description(plain.id, &description, "model")
                .unwrap();
            if !dated {
                library
                    .conn
                    .execute("UPDATE shots SET modified_at = NULL", [])
                    .unwrap();
            }
            fs::create_dir_all(after.parent().unwrap()).unwrap();
            fs::rename(&before, &after).unwrap();

            library.rescan(&after).unwrap();
            let shots = library.list(0, MAX_PAGE).unwrap().shots;
            assert_eq!(shots.len(), 4);
            assert!(shots.iter().all(|shot| shot.path.is_file()));
            for shot in &shots {
                assert_eq!(
                    has_marks(shot),
                    shot.file_name != plain.file_name,
                    "{shot:?}"
                );
            }
            let plain = shots
                .iter()
                .find(|shot| shot.file_name == plain.file_name)
                .unwrap();
            assert_eq!(library.ocr_text(plain.id).unwrap().unwrap(), "total 42");
            assert_eq!(plain.ai_description.as_deref(), Some("A receipt."));
            assert_eq!(plain.ai_tags, ["paper"]);
            assert!(!library.rescan(&after).unwrap().changed());
        }
    }

    #[test]
    fn captures_keep_their_marks_in_both_places_when_the_old_folder_returns() {
        let dir = TempDir::new().unwrap();
        let (before, away, copy) = (
            dir.path().join("Drive"),
            dir.path().join("Unplugged"),
            dir.path().join("Copy"),
        );
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(&before, 1, (8, 8))).unwrap();
        star(&mut library, &shot.path);
        let taken = fs::metadata(&shot.path).unwrap().modified().unwrap();
        fs::rename(&before, &away).unwrap();
        fs::create_dir_all(copy.join(ORIGINALS_DIR)).unwrap();
        for file in fs::read_dir(away.join(ORIGINALS_DIR)).unwrap().flatten() {
            let to = copy.join(ORIGINALS_DIR).join(file.file_name());
            fs::copy(file.path(), &to).unwrap();
            fs::File::options()
                .write(true)
                .open(&to)
                .unwrap()
                .set_modified(taken)
                .unwrap();
        }
        library.rescan(&copy).unwrap();
        assert!(has_marks(&only_shot(&library)));

        fs::rename(&away, &before).unwrap();
        library.rescan(&copy).unwrap();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        assert_eq!(shots.len(), 2);
        assert!(shots.iter().all(has_marks));
    }

    #[test]
    fn a_path_keeps_its_digits_in_every_spelling() {
        use unicode_normalization::char::decompose_canonical;
        for found in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            let text = found.to_string();
            let mut pieces = folded_path(Path::new(&text));
            decompose_canonical(found, |piece| pieces.push(piece));
            assert_eq!(
                pieces.bytes().any(|byte| byte.is_ascii_digit()),
                found.is_ascii_digit(),
                "{found:?}"
            );
        }
        let (composed, apart) = (
            "/Caf\u{e9}/2026 \u{2013} 3.png",
            "/CAFE\u{301}/2026 \u{2013} 3.PNG",
        );
        assert_eq!(
            folded_path(Path::new(composed)),
            folded_path(Path::new(apart))
        );
        assert_eq!(last_digits(composed), last_digits(apart));
        assert_ne!(
            last_digits(composed),
            last_digits("/Caf\u{e9}/2026 \u{2013} 4.png")
        );
    }

    fn library_of(folder: &Path, hidden: usize, shown: usize) -> LibraryState {
        fs::create_dir_all(folder).unwrap();
        let folder = canonical(folder);
        let library = Library::open(&folder.join(LIBRARY_FILE)).unwrap();
        library.conn.execute_batch("BEGIN").unwrap();
        for n in 0..hidden + shown {
            let path = folder.join(format!("2026-03-07 09-05-01 \u{2013} Firefox ({n}).png"));
            if n < hidden {
                fs::write(&path, b"picture").unwrap();
            }
            library
                .conn
                .execute(
                    "INSERT INTO shots (path, thumb_path, captured_at, missing)
                     VALUES (?1, '', ?2, ?3)",
                    params![path_text(&path), n as i64, n < hidden],
                )
                .unwrap();
        }
        library.conn.execute_batch("COMMIT").unwrap();
        LibraryState::new(library)
    }

    #[test]
    fn many_files_that_come_back_do_not_hold_the_library_up() {
        let dir = TempDir::new().unwrap();
        let state = library_of(dir.path(), 300, 3_000);
        let started = Instant::now();
        assert!(state.find_returned().unwrap());
        let took = started.elapsed();
        assert_eq!(state.lock().count().unwrap(), 3_300);
        assert!(took < std::time::Duration::from_secs(4), "{took:?}");
    }

    #[test]
    fn an_original_is_still_starred_after_its_copy_was_deleted() {
        let dir = TempDir::new().unwrap();
        let [drive, away, folder] =
            ["Drive", "Unplugged", "Copy"].map(|name| dir.path().join(name));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(&drive, 1, (8, 8))).unwrap();
        star(&mut library, &shot.path);
        fs::rename(&drive, &away).unwrap();
        fs::create_dir_all(folder.join(ORIGINALS_DIR)).unwrap();
        for file in fs::read_dir(away.join(ORIGINALS_DIR)).unwrap().flatten() {
            let to = folder.join(ORIGINALS_DIR).join(file.file_name());
            fs::copy(file.path(), to).unwrap();
        }
        library.rescan(&folder).unwrap();
        let copy = only_shot(&library);
        assert!(has_marks(&copy));
        library.delete(copy.id).unwrap();

        fs::rename(&away, &drive).unwrap();
        library.rescan(&folder).unwrap();

        let back = only_shot(&library);
        assert_eq!(back.path, shot.path);
        assert!(has_marks(&back));
        let everything = crate::settings::Retention {
            image: Some(0),
            ..Default::default()
        };
        let due = crate::storage::due(&library, &everything, i64::MAX).unwrap();
        assert!(due.is_empty());
    }

    #[test]
    fn a_file_renamed_in_the_file_manager_keeps_its_marks() {
        for with_sidecar in [true, false] {
            let dir = TempDir::new().unwrap();
            let mut library = Library::open_in_memory().unwrap();
            let shot = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
            let other = library.add_capture(&shoot(dir.path(), 2, (8, 8))).unwrap();
            star(&mut library, &shot.path);
            let gif = record_gif(dir.path(), "demo.gif");
            library.rescan(dir.path()).unwrap();
            star(&mut library, &gif);

            let renamed = shot.path.with_file_name("Invoice March.png");
            fs::rename(&shot.path, &renamed).unwrap();
            if with_sidecar {
                fs::rename(capture::meta_path(&shot.path), capture::meta_path(&renamed)).unwrap();
            }
            fs::rename(&gif, gif.with_file_name("tour.gif")).unwrap();
            library.rescan(dir.path()).unwrap();

            let shots = library.list(0, MAX_PAGE).unwrap().shots;
            assert_eq!(shots.len(), 3);
            for found in &shots {
                assert_eq!(has_marks(found), found.file_name != other.file_name);
            }
            let found = shots
                .iter()
                .find(|found| found.file_name == "Invoice March.png")
                .unwrap();
            assert_eq!(found.captured_at, shot.captured_at);
            assert_eq!(found.app, shot.app);
            assert_eq!(library.known().unwrap().len(), 3, "no hidden row is left");
        }
    }

    #[test]
    fn marks_never_go_to_a_file_that_may_be_another() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        star(&mut library, &shot.path);
        let modified = fs::metadata(&shot.path).unwrap().modified().unwrap();
        let same_bytes = shoot(dir.path(), 2, (8, 8));
        assert_eq!(
            fs::metadata(&same_bytes).unwrap().len(),
            shot.bytes.unwrap()
        );
        fs::File::options()
            .write(true)
            .open(&same_bytes)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let bare = shot.path.with_file_name("bare.png");
        fs::copy(&shot.path, &bare).unwrap();
        touch(&bare, 1_700_000_000);
        fs::remove_file(&shot.path).unwrap();

        library.rescan(dir.path()).unwrap();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        assert_eq!(shots.len(), 2);
        assert!(!shots.iter().any(|shot| shot.keep));

        fs::write(&shot.path, png_bytes((8, 8))).unwrap();
        library.rescan(dir.path()).unwrap();
        let back = library.id_for_path(&shot.path).unwrap().unwrap();
        assert_eq!(back, shot.id, "the marks wait for the file itself");
    }

    #[test]
    fn two_copies_of_a_lost_capture_get_no_marks() {
        let dir = TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&shoot(dir.path(), 1, (8, 8))).unwrap();
        star(&mut library, &shot.path);
        for name in ["one.png", "two.png"] {
            let copy = shot.path.with_file_name(name);
            fs::copy(&shot.path, &copy).unwrap();
            fs::copy(capture::meta_path(&shot.path), capture::meta_path(&copy)).unwrap();
        }
        fs::remove_file(&shot.path).unwrap();
        library.rescan(dir.path()).unwrap();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        assert_eq!(shots.len(), 2);
        assert!(!shots.iter().any(|shot| shot.keep));
        let everything = crate::settings::Retention {
            image: Some(0),
            ..Default::default()
        };
        let due = crate::storage::due(&library, &everything, i64::MAX).unwrap();
        assert!(due.is_empty(), "either may be the starred one");
    }

    fn queued(state: &LibraryState) -> Vec<String> {
        let library = state.lock();
        let shots = library.list(0, MAX_PAGE).unwrap().shots;
        shots
            .into_iter()
            .filter(|shot| library.ai_state(shot.id).unwrap() == 0)
            .map(|shot| shot.file_name)
            .collect()
    }

    #[test]
    fn captures_that_were_only_found_are_not_described_when_only_new_ones_are() {
        for skips in [true, false] {
            let dir = TempDir::new().unwrap();
            let old = dir.path().join("old");
            shoot(&old, 1, (4, 4));
            shoot(&old, 2, (4, 4));
            let state = LibraryState::new(Library::open_in_memory().unwrap());
            state.skip_found(skips);
            let waiting = |count: usize| if skips { 0 } else { count };
            state.rescan(&old, None).unwrap();
            assert_eq!(queued(&state).len(), waiting(2), "another save folder");

            let moved = dir.path().join("moved");
            fs::rename(&old, &moved).unwrap();
            fs::create_dir_all(old.join(ORIGINALS_DIR)).unwrap();
            state.rescan(&moved, None).unwrap();
            assert_eq!(state.lock().count().unwrap(), 2);
            assert_eq!(queued(&state).len(), waiting(2), "a moved folder");

            let taken = state.add_capture(&shoot(&moved, 3, (4, 4))).unwrap();
            assert!(queued(&state).contains(&taken.file_name), "a new capture");
            state.rescan(&moved, None).unwrap();
            assert!(queued(&state).contains(&taken.file_name));

            let away = dir.path().join("away");
            fs::rename(&moved, &away).unwrap();
            state.rescan(&moved, None).unwrap();
            assert_eq!(state.lock().count().unwrap(), 0);
            fs::rename(&away, &moved).unwrap();
            assert!(state.look_again().unwrap());
            assert_eq!(state.lock().count().unwrap(), 3);
            assert_eq!(queued(&state).len(), waiting(3), "a drive that is back");

            state.duplicate(taken.id).unwrap();
            assert_eq!(queued(&state).len(), waiting(4), "a copy");
        }
    }

    #[test]
    fn a_temporary_library_never_queues_what_it_finds() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join(LIBRARY_FILE), b"not a database, just text").unwrap();
        shoot(dir.path(), 1, (4, 4));
        let state = open_for_app(dir.path());
        assert_eq!(state.unopened(), Some(Unopened::Unreadable));
        state.skip_found(false);
        state.rescan(dir.path(), None).unwrap();
        assert_eq!(state.lock().count().unwrap(), 1);
        assert!(queued(&state).is_empty());
    }

    #[test]
    fn a_newer_library_is_told_apart_from_a_damaged_one_and_left_as_it_is() {
        let dir = TempDir::new().unwrap();
        assert_eq!(open_for_app(dir.path()).unopened(), None);
        let db = dir.path().join(LIBRARY_FILE);
        Connection::open(&db)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        let before = fs::read(&db).unwrap();
        let state = open_for_app(dir.path());
        assert_eq!(state.unopened(), Some(Unopened::Newer));
        shoot(dir.path(), 1, (4, 4));
        state.rescan(dir.path(), None).unwrap();
        assert_eq!(fs::read(&db).unwrap(), before);
    }

    #[test]
    fn libraries_of_earlier_versions_open_with_every_mark_and_stay_due_for_cleanup() {
        for version in [6, MIGRATIONS.len()] {
            let dir = TempDir::new().unwrap();
            let db = dir.path().join(LIBRARY_FILE);
            let image = canonical(&shoot(dir.path(), 1, (8, 8)));
            let plain = canonical(&shoot(dir.path(), 2, (8, 8)));
            let gif = canonical(&record_gif(dir.path(), "2026-03-07 09-05-03.gif"));
            let named = canonical(&record_gif(dir.path(), "demo.gif"));
            let conn = if version == 6 {
                let conn = Connection::open(&db).unwrap();
                for (index, sql) in MIGRATIONS.iter().take(version).enumerate() {
                    conn.execute_batch(sql).unwrap();
                    conn.pragma_update(None, "user_version", index as i64 + 1)
                        .unwrap();
                }
                conn
            } else {
                Library::open(&db).unwrap().conn
            };
            for (path, kind, mode) in [
                (&image, "image", Some("region")),
                (&plain, "image", Some("region")),
                (&gif, "gif", None),
                (&named, "gif", None),
            ] {
                conn.execute(
                    "INSERT INTO shots (path, thumb_path, captured_at, mode, width, height, kind,
                                        keep, notes, ocr_text, ocr_state, ai_state)
                     VALUES (?1, ?2, 1000, ?3, 8, 8, ?4, ?5, ?6, 'read', 1, 3)",
                    params![
                        path_text(path),
                        path_text(&thumb_path(path)),
                        mode,
                        kind,
                        path == &image,
                        if path == &image { "the invoice" } else { "" },
                    ],
                )
                .unwrap();
            }
            conn.execute("INSERT INTO shot_tags VALUES (1, 'tax')", [])
                .unwrap();
            drop(conn);

            let mut library = Library::open(&db).unwrap();
            library.rescan(dir.path()).unwrap();
            library.rescan(dir.path()).unwrap();

            let shots = library.list(0, MAX_PAGE).unwrap().shots;
            assert_eq!(shots.len(), 4);
            assert!(has_marks(&library.get(1).unwrap()));
            assert_eq!(library.ocr_text(2).unwrap().as_deref(), Some("read"));
            let everything = crate::settings::Retention {
                image: Some(0),
                gif: Some(0),
                ..Default::default()
            };
            let due = crate::storage::due(&library, &everything, i64::MAX).unwrap();
            let paths: Vec<&Path> = due.iter().map(|shot| shot.path.as_path()).collect();
            assert_eq!(paths, [plain.as_path(), gif.as_path()]);
        }
    }

    fn touch(path: &Path, seconds: u64) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap();
    }

    fn png_bytes(size: (u32, u32)) -> Vec<u8> {
        let image = RgbaImage::from_pixel(size.0, size.1, Rgba([200, 0, 0, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn an_unedited_capture_has_no_edits_and_a_fresh_thumbnail() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();

        let shot = library.add_capture(&png).unwrap();

        assert_eq!(shot.edited_at, None);
        assert!(!shot.thumb_stale);
        assert!(shot.thumb_path.is_file());
    }

    #[test]
    fn an_edited_capture_gets_no_thumbnail_from_its_original() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        fs::write(
            capture::annotations_path(&png),
            r#"{"version":1,"shapes":[]}"#,
        )
        .unwrap();
        touch(&capture::annotations_path(&png), 5_000);
        let mut library = Library::open_in_memory().unwrap();

        let shot = library.add_capture(&png).unwrap();

        assert_eq!(shot.edited_at, Some(5_000_000));
        assert!(shot.thumb_stale);
        assert!(!shot.thumb_path.exists());
        assert!(matches!(
            library.thumbnail(shot.id),
            Err(LibraryError::NoThumbnail)
        ));
        library.rescan(dir.path()).unwrap();
        assert!(
            !shot.thumb_path.exists(),
            "a rescan leaves it to the Library"
        );
    }

    #[test]
    fn a_thumbnail_older_than_the_edits_is_stale_until_it_is_saved_again() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let original = fs::read(&shot.thumb_path).unwrap();
        fs::write(
            capture::annotations_path(&png),
            r#"{"version":1,"shapes":[]}"#,
        )
        .unwrap();
        touch(&shot.thumb_path, 1_000);
        touch(&capture::annotations_path(&png), 2_000);

        let edited = library.get(shot.id).unwrap();
        assert_eq!(edited.edited_at, Some(2_000_000));
        assert!(edited.thumb_stale);
        assert_eq!(library.thumbnail(shot.id).unwrap(), original);

        save_thumbnail(&png, &png_bytes((800, 400)), &edited.thumb_path, 2_000_000).unwrap();

        let saved = library.get(shot.id).unwrap();
        assert!(!saved.thumb_stale);
        assert_eq!(
            image::image_dimensions(&saved.thumb_path).unwrap(),
            (THUMB_SIZE, 200)
        );
        let leftovers: Vec<_> = fs::read_dir(saved.thumb_path.parent().unwrap())
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "tmp")
            })
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn a_thumbnail_drawn_from_edits_saved_again_since_is_not_kept() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let sidecar = capture::annotations_path(&png);
        fs::write(&sidecar, r#"{"version":1,"shapes":[]}"#).unwrap();
        touch(&shot.thumb_path, 1_000);
        touch(&sidecar, 2_000);
        let read = shot_annotations(&png, false).unwrap();
        assert_eq!(read.edited_at, Some(2_000_000));
        touch(&sidecar, 3_000);
        let before = fs::read(&shot.thumb_path).unwrap();

        assert!(matches!(
            save_thumbnail(&png, &png_bytes((8, 8)), &shot.thumb_path, 2_000_000),
            Err(LibraryError::OutOfDate)
        ));
        assert_eq!(fs::read(&shot.thumb_path).unwrap(), before);
        assert!(library.get(shot.id).unwrap().thumb_stale);
    }

    #[test]
    fn a_saved_thumbnail_is_stamped_with_the_edits_it_was_drawn_from() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let sidecar = capture::annotations_path(&png);
        fs::write(&sidecar, r#"{"version":1,"shapes":[]}"#).unwrap();
        touch(&sidecar, 2_000);

        save_thumbnail(&png, &png_bytes((8, 8)), &shot.thumb_path, 2_000_000).unwrap();
        assert!(!library.get(shot.id).unwrap().thumb_stale);
        touch(&sidecar, 2_500);
        assert!(library.get(shot.id).unwrap().thumb_stale);
    }

    #[test]
    fn a_saved_thumbnail_must_be_a_png() {
        let dir = TempDir::new().unwrap();
        let thumb = dir.path().join("thumbs").join("shot.png");
        assert!(save_thumbnail(&dir.path().join("shot.png"), b"not a png", &thumb, 0).is_err());
        assert!(!thumb.exists());
    }

    #[test]
    fn a_shots_annotations_come_with_its_scale_and_a_corrupt_sidecar_is_an_error() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        assert_eq!(shot_annotations(&png, false).unwrap().annotations, None);
        let doc = serde_json::json!({"version": 1, "shapes": []});
        fs::write(capture::annotations_path(&png), doc.to_string()).unwrap();

        let read = shot_annotations(&png, false).unwrap();
        assert_eq!(read.annotations, Some(doc));
        assert_eq!(
            read.scale_factor,
            capture::valid_scale(read_meta(&png).and_then(|meta| meta.scale_factor))
        );

        fs::write(capture::annotations_path(&png), "{not json").unwrap();
        assert!(shot_annotations(&png, false).is_err());
    }

    #[test]
    fn recordings_have_no_edits() {
        let dir = TempDir::new().unwrap();
        let gif = record_gif(dir.path(), "clip.gif");
        fs::write(capture::annotations_path(&gif), "{}").unwrap();
        assert_eq!(
            edit_state(ShotKind::Gif, &gif, &thumb_path(&gif)),
            (None, false)
        );
    }

    #[test]
    fn thumbnails_go_beside_originals() {
        assert_eq!(
            thumb_path(Path::new("/p/Grab-it/originals/Grab-it 1.png")),
            PathBuf::from("/p/Grab-it/thumbs/Grab-it 1.png")
        );
        assert_eq!(
            thumb_path(Path::new("/elsewhere/shot.png")),
            PathBuf::from("/elsewhere/thumbs/shot.png")
        );
    }

    #[test]
    fn rename_moves_the_file_sidecars_and_thumbnail_and_keeps_the_row() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        fs::write(
            capture::annotations_path(&png),
            r#"{"version":1,"shapes":[]}"#,
        )
        .unwrap();
        library.set_tags(shot.id, &["bug".into()]).unwrap();
        library.set_notes(shot.id, "login page").unwrap();
        let assets = capture::assets_dir(&png);
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("added.png"), b"added").unwrap();

        let renamed = library.rename(shot.id, "  Login bug  ").unwrap();

        assert!(!assets.exists());
        assert_eq!(
            fs::read(capture::assets_dir(&renamed.path).join("added.png")).unwrap(),
            b"added"
        );

        assert_eq!(renamed.id, shot.id);
        assert_eq!(renamed.file_name, "Login bug.png");
        assert_eq!(renamed.path, shot.path.with_file_name("Login bug.png"));
        assert_eq!(renamed.thumb_path, thumb_path(&renamed.path));
        assert_eq!(renamed.tags, vec!["bug".to_string()]);
        assert_eq!(renamed.notes, "login page");
        assert!(renamed.path.is_file());
        assert!(capture::meta_path(&renamed.path).is_file());
        assert!(capture::annotations_path(&renamed.path).is_file());
        assert!(renamed.thumb_path.is_file());
        assert!(!png.exists());
        assert!(!capture::meta_path(&png).exists());
        assert!(!capture::annotations_path(&png).exists());
        assert!(!shot.thumb_path.exists());
        assert_eq!(library.count().unwrap(), 1);
        assert_eq!(library.id_for_path(&renamed.path).unwrap(), Some(shot.id));
    }

    #[test]
    fn rename_keeps_the_extension_whether_or_not_it_is_typed() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();

        assert_eq!(
            library.rename(shot.id, "First.PNG").unwrap().file_name,
            "First.png"
        );
        assert_eq!(
            library.rename(shot.id, "notes.v2").unwrap().file_name,
            "notes.v2.png"
        );
        assert_eq!(
            library.rename(shot.id, "notes.v2").unwrap().file_name,
            "notes.v2.png"
        );
    }

    #[test]
    fn rename_moves_a_recordings_sidecars() {
        let dir = TempDir::new().unwrap();
        let mp4 = record_mp4(dir.path(), "a.mp4");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let shot = library.list(0, MAX_PAGE).unwrap().shots.remove(0);

        let renamed = library.rename(shot.id, "Demo").unwrap();

        assert_eq!(renamed.file_name, "Demo.mp4");
        assert_eq!(renamed.kind, ShotKind::Video);
        assert!(crate::record::cursor_path(&renamed.path).is_file());
        assert!(crate::recording_editor::edits_path(&renamed.path).is_file());
        assert!(crate::record::sound_path(&renamed.path).is_file());
        assert!(crate::transcribe::transcript_path(&renamed.path).is_file());
        assert!(!mp4.exists());
        assert!(!crate::transcribe::transcript_path(&mp4).exists());
        assert!(!crate::record::cursor_path(&mp4).exists());
        assert!(!crate::record::sound_path(&mp4).exists());
    }

    #[test]
    fn rename_refuses_taken_and_invalid_names_and_touches_nothing() {
        let dir = TempDir::new().unwrap();
        let first = shoot(dir.path(), 1, (4, 4));
        let second = shoot(dir.path(), 2, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&first).unwrap();
        let other = library.add_capture(&second).unwrap();
        let other_stem = second.file_stem().unwrap().to_string_lossy().into_owned();
        fs::write(first.with_file_name("Orphan.annotations.json"), "{}").unwrap();

        assert!(matches!(
            library.rename(shot.id, &other_stem),
            Err(LibraryError::NameTaken(_))
        ));
        assert!(matches!(
            library.rename(shot.id, "Orphan"),
            Err(LibraryError::NameTaken(_))
        ));
        for bad in [
            "",
            "   ",
            ".hidden",
            "trailing.",
            "a/b",
            "a\\b",
            "what?",
            "CON",
            "lpt1",
            "tab\there",
        ] {
            assert!(
                matches!(library.rename(shot.id, bad), Err(LibraryError::BadName(_))),
                "{bad:?} is refused"
            );
        }
        assert!(matches!(
            library.rename(shot.id, &"x".repeat(MAX_NAME_CHARS + 1)),
            Err(LibraryError::BadName(_))
        ));
        assert!(matches!(
            library.rename(999, "Fine"),
            Err(LibraryError::NotFound(999))
        ));

        assert!(first.is_file());
        assert!(second.is_file());
        assert_eq!(library.get(shot.id).unwrap().path, shot.path);
        assert_eq!(library.get(other.id).unwrap().path, other.path);
        assert_eq!(
            library.rename(shot.id, "Console").unwrap().file_name,
            "Console.png"
        );
    }

    #[test]
    fn rename_refuses_a_name_whose_assets_folder_exists() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let stray = capture::assets_dir(&png.with_file_name("Login bug.png"));
        fs::create_dir_all(&stray).unwrap();

        assert!(matches!(
            library.rename(shot.id, "Login bug"),
            Err(LibraryError::NameTaken(_))
        ));
        assert!(png.is_file());
    }

    #[test]
    fn rename_refuses_a_name_too_long_for_a_sidecar_and_touches_nothing() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        fs::write(capture::annotations_path(&png), "{}").unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let name = "\u{8a9e}".repeat(80);
        assert!(format!("{name}.png").len() <= MAX_NAME_BYTES);

        assert!(matches!(
            library.rename(shot.id, &name),
            Err(LibraryError::BadName(_))
        ));
        assert!(png.is_file());
        assert!(capture::meta_path(&png).is_file());
        assert!(capture::annotations_path(&png).is_file());
        assert_eq!(library.get(shot.id).unwrap().path, shot.path);
        let renamed = library.rename(shot.id, &"\u{8a9e}".repeat(20)).unwrap();
        assert!(capture::annotations_path(&renamed.path).is_file());
    }

    #[test]
    fn rename_refuses_a_name_another_row_holds_even_when_its_file_is_gone() {
        let dir = TempDir::new().unwrap();
        let first = shoot(dir.path(), 1, (4, 4));
        let second = shoot(dir.path(), 2, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&first).unwrap();
        let other = library.add_capture(&second).unwrap();
        fs::remove_file(&other.path).unwrap();
        fs::remove_file(capture::meta_path(&other.path)).unwrap();

        let stem = other
            .path
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(matches!(
            library.rename(shot.id, &stem),
            Err(LibraryError::NameTaken(_))
        ));
        assert!(first.is_file());
    }

    #[test]
    fn duplicate_copies_the_file_sidecars_tags_and_notes_to_a_free_name() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        fs::write(
            capture::annotations_path(&png),
            r#"{"version":1,"shapes":[]}"#,
        )
        .unwrap();
        library.set_tags(shot.id, &["bug".into()]).unwrap();
        library.set_notes(shot.id, "login page").unwrap();
        library.set_keep(shot.id, true).unwrap();
        let assets = capture::assets_dir(&png);
        fs::create_dir_all(&assets).unwrap();
        fs::write(assets.join("added.png"), b"added").unwrap();
        let state = LibraryState::new(library);
        let stem = png.file_stem().unwrap().to_string_lossy().into_owned();

        let copy = state.duplicate(shot.id).unwrap();
        assert_eq!(
            fs::read(capture::assets_dir(&copy.path).join("added.png")).unwrap(),
            b"added"
        );
        assert!(
            assets.join("added.png").is_file(),
            "the original keeps its images"
        );
        let again = state.duplicate(shot.id).unwrap();

        assert_ne!(copy.id, shot.id);
        assert_eq!(copy.file_name, format!("{stem} copy.png"));
        assert_eq!(again.file_name, format!("{stem} copy 2.png"));
        assert_eq!(copy.kind, ShotKind::Image);
        assert_eq!(copy.captured_at, shot.captured_at);
        assert_eq!((copy.width, copy.height), (shot.width, shot.height));
        assert_eq!(copy.app, shot.app);
        assert_eq!(copy.tags, vec!["bug".to_string()]);
        assert_eq!(copy.notes, "login page");
        assert!(!copy.keep, "Keep forever is not copied");
        assert_eq!(fs::read(&copy.path).unwrap(), fs::read(&png).unwrap());
        assert!(capture::meta_path(&copy.path).is_file());
        assert!(capture::annotations_path(&copy.path).is_file());
        assert!(copy.thumb_path.is_file());
        assert!(png.is_file(), "the original stays");
        assert_eq!(state.lock().count().unwrap(), 3);
    }

    #[test]
    fn duplicate_copies_a_recording_with_its_length_and_sidecars() {
        let dir = TempDir::new().unwrap();
        record_mp4(dir.path(), "a.mp4");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let shot = library.list(0, MAX_PAGE).unwrap().shots.remove(0);
        let state = LibraryState::new(library);

        let copy = state.duplicate(shot.id).unwrap();

        assert_eq!(copy.file_name, "a copy.mp4");
        assert_eq!(copy.kind, ShotKind::Video);
        assert_eq!(copy.bytes, shot.bytes);
        assert!(crate::record::cursor_path(&copy.path).is_file());
        assert!(crate::recording_editor::edits_path(&copy.path).is_file());
        assert!(crate::record::sound_path(&copy.path).is_file());
        assert!(crate::transcribe::transcript_path(&copy.path).is_file());
    }

    #[test]
    fn duplicate_skips_names_a_file_already_has() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let stem = png.file_stem().unwrap().to_string_lossy().into_owned();
        fs::write(
            png.with_file_name(format!("{stem} copy.png")),
            b"someone else's",
        )
        .unwrap();
        let state = LibraryState::new(library);

        let copy = state.duplicate(shot.id).unwrap();

        assert_eq!(copy.file_name, format!("{stem} copy 2.png"));
        assert_eq!(
            fs::read(png.with_file_name(format!("{stem} copy.png"))).unwrap(),
            b"someone else's"
        );
    }

    #[test]
    fn a_folder_or_notes_of_another_app_stay_when_the_picture_goes() {
        let dir = TempDir::new().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let own = folder.join("own.png");
        let theirs = folder.join("report.png");
        for png in [&own, &theirs] {
            RgbaImage::new(4, 4).save(png).unwrap();
        }
        crate::editor::add_rgba_image(&own, &[0; 4], 1, 1).unwrap();
        crate::editor::add_rgba_image(&own, &[0; 4], 1, 1).unwrap();
        fs::write(capture::assets_dir(&own).join(".DS_Store"), b"x").unwrap();
        assert!(loose_files(&own).contains(&capture::assets_dir(&own)));

        let assets = capture::assets_dir(&theirs);
        crate::editor::add_rgba_image(&theirs, &[0; 4], 1, 1).unwrap();
        fs::create_dir_all(assets.join("2026")).unwrap();
        let picture = assets.join("image-20260307090501123.png");
        fs::write(&picture, b"theirs").unwrap();
        let meta = capture::meta_path(&theirs);
        fs::write(&meta, r#"{"title":"Report"}"#).unwrap();
        assert_eq!(
            loose_files(&theirs),
            [theirs.clone(), capture::annotations_path(&theirs)]
        );

        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&theirs).unwrap();
        assert!(!trashed_files(&shot).contains(&assets));
        assert!(!trashed_files(&shot).contains(&meta));
        library.delete(shot.id).unwrap();
        assert!(!theirs.exists());
        assert!(picture.is_file() && assets.join("2026").is_dir() && meta.is_file());

        let shot = library.add_capture(&own).unwrap();
        library.delete(shot.id).unwrap();
        assert!(!capture::assets_dir(&own).exists());
    }

    #[test]
    fn a_file_outside_the_library_goes_with_its_sidecars_and_assets() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let png = folder.join("shot.png");
        assert_eq!(
            loose_files(&png),
            [
                png.clone(),
                capture::annotations_path(&png),
                capture::assets_dir(&png),
                capture::meta_path(&png),
            ]
        );
        let jpg = folder.join("shot.jpg");
        fs::write(&jpg, b"jpg").unwrap();
        assert_eq!(
            loose_files(&png),
            [png.clone(), capture::annotations_path(&png)]
        );
        let mp4 = folder.join("clip.mp4");
        let with_mp4 = loose_files(&mp4);
        for sidecar in [
            crate::record::cursor_path(&mp4),
            crate::record::sound_path(&mp4),
            crate::recording_editor::edits_path(&mp4),
            crate::transcribe::transcript_path(&mp4),
        ] {
            assert!(with_mp4.contains(&sidecar), "{}", sidecar.display());
        }
        assert!(!with_mp4.contains(&thumb_path(&mp4)));
        let gif = folder.join("clip.gif");
        assert!(loose_files(&gif).len() > 1);
        fs::write(&mp4, b"mp4").unwrap();
        assert_eq!(loose_files(&gif), [gif]);
    }
    #[test]
    fn trash_moves_the_file_and_sidecars_deletes_the_thumbnail_and_drops_the_row() {
        let dir = TempDir::new().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let png = shoot(&folder, 1, (4, 4));
        fs::write(capture::annotations_path(&png), "{}").unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let state = LibraryState::new(library);
        let calls = Mutex::new(Vec::new());
        let remove = |files: &[PathBuf], removal: crate::settings::Removal| -> io::Result<()> {
            calls.lock().unwrap().push((files.to_vec(), removal));
            Ok(())
        };

        state.trash(shot.id, &remove).unwrap();

        let calls = calls.into_inner().unwrap();
        assert_eq!(calls.len(), 1);
        let (files, removal) = &calls[0];
        assert_eq!(removal, &crate::settings::Removal::Trash);
        assert_eq!(files[0], png, "the main file goes first");
        assert!(files.contains(&capture::meta_path(&png)));
        assert!(files.contains(&capture::annotations_path(&png)));
        assert!(files.contains(&capture::assets_dir(&png)));
        assert!(
            !files.contains(&shot.thumb_path),
            "the thumbnail is not put in the Trash"
        );
        assert!(!shot.thumb_path.exists(), "the thumbnail is deleted");
        assert_eq!(state.lock().count().unwrap(), 0);
    }

    #[test]
    fn trash_that_fails_keeps_the_row_and_thumbnail() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let state = LibraryState::new(library);
        let remove = |_: &[PathBuf], _: crate::settings::Removal| -> io::Result<()> {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "no Trash here",
            ))
        };

        assert!(state.trash(shot.id, &remove).is_err());

        assert!(shot.thumb_path.is_file());
        assert_eq!(state.lock().get(shot.id).unwrap().path, shot.path);
        assert!(matches!(
            state.trash(999, &remove),
            Err(LibraryError::NotFound(999))
        ));
    }

    #[test]
    fn export_writes_a_screenshot_as_png_jpg_or_webp_by_extension() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (6, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();

        let as_png = export_shot(&shot, &out.join("a.png")).unwrap();
        assert_eq!(as_png, out.join("a.png"));
        assert_eq!(
            fs::read(&as_png).unwrap(),
            fs::read(&png).unwrap(),
            "the original's bytes"
        );

        for (name, format) in [
            ("b.jpg", image::ImageFormat::Jpeg),
            ("c.JPEG", image::ImageFormat::Jpeg),
            ("d.webp", image::ImageFormat::WebP),
        ] {
            let written = export_shot(&shot, &out.join(name)).unwrap();
            let bytes = fs::read(&written).unwrap();
            assert_eq!(image::guess_format(&bytes).unwrap(), format, "{name}");
            let decoded = image::load_from_memory(&bytes).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (6, 4), "{name}");
        }
        let webp = image::open(out.join("d.webp")).unwrap().to_rgba8();
        assert_eq!(
            webp.get_pixel(0, 0),
            &Rgba([10, 20, 30, 255]),
            "WebP is lossless"
        );
        let mut names: Vec<String> = fs::read_dir(&out)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["a.png", "b.jpg", "c.JPEG", "d.webp"]);
    }

    #[test]
    fn a_jpeg_named_png_is_listed_and_exported_as_a_real_png() {
        let dir = TempDir::new().unwrap();
        let saved = dir.path().join("from a page.png");
        image::RgbImage::new(6, 4)
            .save_with_format(&saved, image::ImageFormat::Jpeg)
            .unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&saved).unwrap();
        assert_eq!((shot.width, shot.height), (6, 4));
        let png = export_shot(&shot, &dir.path().join("out.png")).unwrap();
        let format = image::guess_format(&fs::read(png).unwrap()).unwrap();
        assert_eq!(format, image::ImageFormat::Png);
    }

    #[test]
    fn exporting_to_jpg_puts_white_behind_the_clear_parts() {
        let dir = TempDir::new().unwrap();
        let mut picture = RgbaImage::new(64, 32);
        for (x, _, pixel) in picture.enumerate_pixels_mut() {
            *pixel = match x / 16 {
                0 => Rgba([0, 0, 0, 0]),
                1 => Rgba([0, 0, 0, 255]),
                2 => Rgba([0, 0, 0, 128]),
                _ => Rgba([10, 120, 230, 255]),
            };
        }
        let png = dir.path().join("clear.png");
        picture.save(&png).unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();

        let jpg = export_shot(&shot, &dir.path().join("clear.jpg")).unwrap();
        let jpg = image::open(jpg).unwrap().to_rgb8();
        for (x, expected) in [
            (8, [255, 255, 255]),
            (24, [0, 0, 0]),
            (40, [127, 127, 127]),
            (56, [10, 120, 230]),
        ] {
            let found = jpg.get_pixel(x, 16).0;
            let near = found.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 4);
            assert!(near, "{found:?} at {x}, not {expected:?}");
        }

        let webp = export_shot(&shot, &dir.path().join("clear.webp")).unwrap();
        assert_eq!(image::open(webp).unwrap().to_rgba8(), picture);
    }

    #[test]
    fn a_capture_too_long_for_webp_is_refused_with_advice() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (1, 16_385));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let target = dir.path().join("long.webp");
        let refused = export_shot(&shot, &target).unwrap_err();
        assert!(refused.contains("Choose another format"), "{refused}");
        assert!(!target.exists());
    }

    #[test]
    fn export_replaces_another_file_but_refuses_other_formats() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let target = dir.path().join("there.png");
        fs::write(&target, b"old").unwrap();

        export_shot(&shot, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), fs::read(&png).unwrap());

        let gif = dir.path().join("x.gif");
        assert!(export_shot(&shot, &gif).is_err());
        assert!(export_shot(&shot, &dir.path().join("no-extension")).is_err());
        assert!(!gif.exists());
    }

    #[test]
    fn export_to_a_folder_takes_the_shots_name_or_the_next_free_one() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let stem = png.file_stem().unwrap().to_string_lossy().into_owned();

        let first = export_shot(&shot, &out).unwrap();
        let second = export_shot(&shot, &out).unwrap();
        let third = export_shot(&shot, &out).unwrap();

        assert_eq!(first, out.join(format!("{stem}.png")));
        assert_eq!(second, out.join(format!("{stem} 2.png")));
        assert_eq!(third, out.join(format!("{stem} 3.png")));
        assert_eq!(fs::read(&first).unwrap(), fs::read(&png).unwrap());
        assert_eq!(fs::read(&second).unwrap(), fs::read(&png).unwrap());
    }

    #[test]
    fn export_copies_a_recording_and_keeps_its_extension() {
        let dir = TempDir::new().unwrap();
        let mp4 = record_mp4(dir.path(), "a.mp4");
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let shot = library.list(0, MAX_PAGE).unwrap().shots.remove(0);
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();

        let copy = export_shot(&shot, &out.join("Demo.mp4")).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), fs::read(&mp4).unwrap());
        let into_folder = export_shot(&shot, &out).unwrap();
        assert_eq!(into_folder, out.join("a.mp4"));

        assert!(export_shot(&shot, &out.join("Demo.png")).is_err());
        assert!(!out.join("Demo.png").exists());
    }

    #[test]
    fn export_never_overwrites_the_shot_or_its_sidecars() {
        let dir = TempDir::new().unwrap();
        let png = shoot(dir.path(), 1, (4, 4));
        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        fs::write(capture::annotations_path(&png), "{}").unwrap();
        let original = fs::read(&png).unwrap();
        let thumbnail = fs::read(&shot.thumb_path).unwrap();

        assert!(export_shot(&shot, &png).is_err());
        let spelled = png
            .parent()
            .unwrap()
            .join("..")
            .join(ORIGINALS_DIR)
            .join(png.file_name().unwrap());
        assert!(export_shot(&shot, &spelled).is_err());
        assert!(export_shot(&shot, &capture::meta_path(&png)).is_err());
        assert!(export_shot(&shot, &capture::annotations_path(&png)).is_err());
        assert!(export_shot(&shot, &shot.thumb_path).is_err());

        let mp4 = record_mp4(dir.path(), "b.mp4");
        library.rescan(dir.path()).unwrap();
        let recording = library
            .get(library.id_for_path(&mp4).unwrap().unwrap())
            .unwrap();
        assert!(export_shot(&recording, &crate::record::cursor_path(&mp4)).is_err());
        assert!(export_shot(&recording, &crate::recording_editor::edits_path(&mp4)).is_err());

        assert_eq!(fs::read(&png).unwrap(), original);
        assert_eq!(fs::read(&shot.thumb_path).unwrap(), thumbnail);
        assert_eq!(
            fs::read_to_string(capture::annotations_path(&png)).unwrap(),
            "{}"
        );
    }

    #[test]
    fn box_thumbnail_rgba_matches_thumbnail_dimensions_and_preserves_solid_colours() {
        for &(w, h) in &[
            (1920, 1080),
            (3840, 2160),
            (1080, 1920),
            (1000, 1000),
            (100_000, 1),
            (1, 100_000),
        ] {
            let got = thumbnail_size(w, h, THUMB_SIZE);
            let want =
                image::DynamicImage::ImageRgba8(image::RgbaImage::new(w.min(4000), h.min(4000)));
            if w <= 4000 && h <= 4000 {
                let expected = want.thumbnail(THUMB_SIZE, THUMB_SIZE);
                assert_eq!(got, (expected.width(), expected.height()), "{w}x{h}");
            } else {
                assert!(got.0 >= 1 && got.1 >= 1);
                assert!(got.0 <= THUMB_SIZE && got.1 <= THUMB_SIZE);
            }
        }

        let solid = image::RgbaImage::from_pixel(1920, 1080, image::Rgba([17, 130, 240, 255]));
        let (tw, th) = thumbnail_size(1920, 1080, THUMB_SIZE);
        let thumb = box_thumbnail_rgba(&solid, tw, th);
        assert_eq!(thumb.dimensions(), (400, 225));
        assert_eq!(thumb.get_pixel(0, 0), &image::Rgba([17, 130, 240, 255]));
        assert_eq!(thumb.get_pixel(399, 224), &image::Rgba([17, 130, 240, 255]));
    }
}
