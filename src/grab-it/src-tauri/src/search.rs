use rusqlite::{params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::library::{
    Library, LibraryResult, LibraryState, MAX_PAGE, SHOT_COLUMN_COUNT, SHOT_COLUMNS, Shot,
    shot_from_row,
};
use crate::unspaced::{SEARCH_BREAK, split_for_search};

const HIT_START: char = '\u{E000}';
const HIT_END: char = '\u{E001}';
const SNIPPET_TOKENS: u32 = 12;
const SPLIT_SNIPPET_TOKENS: u32 = 40;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchQuery {
    pub text: String,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub app: Option<String>,
    pub tag: Option<String>,
    pub category: Option<String>,
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum MatchField {
    Text,
    Tags,
    Notes,
    App,
    WindowTitle,
    Description,
}

const FIELDS: [MatchField; 7] = [
    MatchField::Text,
    MatchField::Tags,
    MatchField::Notes,
    MatchField::App,
    MatchField::WindowTitle,
    MatchField::Description,
    MatchField::Tags,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct SnippetPart {
    pub text: String,
    pub hit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub shot: Shot,
    pub field: Option<MatchField>,
    pub snippet: Vec<SnippetPart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub hits: Vec<SearchHit>,
    pub offset: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FilterOptions {
    pub apps: Vec<String>,
    pub tags: Vec<String>,
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct NameCount {
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, specta::Type)]
pub struct SidebarSummary {
    pub total: u32,
    pub recordings: u32,
    pub apps: Vec<NameCount>,
    pub tags: Vec<NameCount>,
}

const SIDEBAR_TAGS: u32 = 8;

const MAX_WORDS: usize = 16;
const MAX_WORD_CHARS: usize = 64;

pub fn fts_query(text: &str) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let word: String = word
            .chars()
            .filter(|c| *c != '"')
            .take(MAX_WORD_CHARS)
            .collect();
        if !word.chars().any(char::is_alphanumeric)
            || words.iter().any(|longer| longer.starts_with(&word))
        {
            continue;
        }
        words.retain(|shorter| !word.starts_with(shorter.as_str()));
        words.push(word);
        if words.len() == MAX_WORDS {
            break;
        }
    }
    let terms: Vec<String> = words
        .iter()
        .map(|word| format!("\"{}\"*", split_for_search(word)))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

fn parse_snippet(raw: &str) -> Vec<SnippetPart> {
    let mut parts: Vec<SnippetPart> = Vec::new();
    let mut current = String::new();
    let mut hit = false;
    for ch in raw.chars() {
        if ch == HIT_START || ch == HIT_END {
            if !current.is_empty() {
                parts.push(SnippetPart {
                    text: std::mem::take(&mut current),
                    hit,
                });
            }
            hit = ch == HIT_START;
        } else if ch != SEARCH_BREAK {
            current.push(if ch == '\n' { ' ' } else { ch });
        }
    }
    if !current.is_empty() {
        parts.push(SnippetPart { text: current, hit });
    }
    parts
}

fn filter_clause(query: &SearchQuery, params: &mut Vec<Value>) -> String {
    let mut clauses = Vec::new();
    if let Some(from) = query.from {
        clauses.push("s.captured_at >= ?");
        params.push(Value::Integer(from));
    }
    if let Some(to) = query.to {
        clauses.push("s.captured_at < ?");
        params.push(Value::Integer(to));
    }
    if let Some(app) = query.app.as_ref().filter(|app| !app.is_empty()) {
        clauses.push("s.app = ?");
        params.push(Value::Text(app.clone()));
    }
    if let Some(tag) = query.tag.as_ref().filter(|tag| !tag.is_empty()) {
        clauses.push(
            "(EXISTS (SELECT 1 FROM shot_tags t WHERE t.shot_id = s.id AND folded(t.tag) = folded(?))
              OR EXISTS (SELECT 1 FROM shot_ai_tags a WHERE a.shot_id = s.id AND folded(a.tag) = folded(?)))",
        );
        params.push(Value::Text(tag.clone()));
        params.push(Value::Text(tag.clone()));
    }
    if let Some(category) = query.category.as_ref().filter(|value| !value.is_empty()) {
        clauses.push("s.ai_category = ?");
        params.push(Value::Text(category.clone()));
    }
    match query.kind.as_deref() {
        Some("image") => clauses.push("s.kind = 'image'"),
        Some("recording") => clauses.push("s.kind <> 'image'"),
        _ => {}
    }
    clauses
        .iter()
        .map(|clause| format!(" AND {clause}"))
        .collect()
}

impl Library {
    pub fn search(
        &self,
        query: &SearchQuery,
        offset: u32,
        limit: u32,
    ) -> LibraryResult<SearchPage> {
        let limit = limit.clamp(1, MAX_PAGE);
        let conn = self.connection();
        let words = fts_query(&query.text);

        let mut params = Vec::new();
        let (from, order, snippets) = match &words {
            Some(words) => {
                params.push(Value::Text(words.clone()));
                let tokens = if words.contains(SEARCH_BREAK) {
                    SPLIT_SNIPPET_TOKENS
                } else {
                    SNIPPET_TOKENS
                };
                let snippets: String = (0..FIELDS.len())
                    .map(|column| {
                        format!(
                            ", snippet(shots_fts, {column}, '{HIT_START}', '{HIT_END}', '…', {tokens})"
                        )
                    })
                    .collect();
                (
                    "shots_fts JOIN shots s ON s.id = shots_fts.rowid WHERE s.missing = 0 AND shots_fts MATCH ?",
                    "shots_fts.rank, s.captured_at DESC, s.id DESC",
                    snippets,
                )
            }
            None => (
                "shots s WHERE s.missing = 0",
                "s.captured_at DESC, s.id DESC",
                String::new(),
            ),
        };
        let filters = filter_clause(query, &mut params);

        let total: u32 = conn.query_row(
            &format!("SELECT COUNT(*) FROM {from}{filters}"),
            params_from_iter(params.iter()),
            |row| row.get(0),
        )?;

        params.push(Value::Integer(limit.into()));
        params.push(Value::Integer(offset.into()));
        let mut stmt = conn.prepare(&format!(
            "SELECT {SHOT_COLUMNS}{snippets} FROM {from}{filters} ORDER BY {order} LIMIT ? OFFSET ?"
        ))?;
        let with_snippets = words.is_some();
        let mut hits = stmt
            .query_map(params_from_iter(params.iter()), |row| {
                let shot = shot_from_row(row)?;
                let mut field = None;
                let mut snippet = Vec::new();
                if with_snippets {
                    for (index, candidate) in FIELDS.iter().enumerate() {
                        let raw: String = row.get(SHOT_COLUMN_COUNT + index)?;
                        if raw.contains(HIT_START) {
                            field = Some(*candidate);
                            snippet = parse_snippet(&raw);
                            break;
                        }
                    }
                }
                Ok(SearchHit {
                    shot,
                    field,
                    snippet,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for hit in &mut hits {
            self.fill_tags(&mut hit.shot)?;
        }
        Ok(SearchPage {
            hits,
            offset,
            total,
        })
    }

    pub fn filter_options(&self) -> LibraryResult<FilterOptions> {
        let conn = self.connection();
        let column = |sql: &str| -> LibraryResult<Vec<String>> {
            let mut stmt = conn.prepare(sql)?;
            let values = stmt
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(values)
        };
        Ok(FilterOptions {
            apps: column(
                "SELECT app FROM shots WHERE missing = 0 AND app IS NOT NULL AND app <> ''
                 GROUP BY app ORDER BY app COLLATE NOCASE",
            )?,
            tags: column(
                "SELECT min(tag) FROM (SELECT shot_id, tag FROM shot_tags UNION ALL SELECT shot_id, tag FROM shot_ai_tags)
                 WHERE shot_id IN (SELECT id FROM shots WHERE missing = 0)
                 GROUP BY folded(tag) ORDER BY min(tag) COLLATE NOCASE",
            )?,
            categories: column(
                "SELECT ai_category FROM shots WHERE missing = 0 AND ai_category IS NOT NULL AND ai_category <> ''
                 GROUP BY ai_category ORDER BY ai_category",
            )?,
        })
    }
}

impl Library {
    pub fn sidebar(&self) -> LibraryResult<SidebarSummary> {
        let conn = self.connection();
        let counts = |sql: &str| -> LibraryResult<Vec<NameCount>> {
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(NameCount {
                        name: row.get(0)?,
                        count: row.get(1)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            Ok(rows)
        };
        let total: u32 =
            conn.query_row("SELECT COUNT(*) FROM shots WHERE missing = 0", [], |row| {
                row.get(0)
            })?;
        let recordings: u32 = conn.query_row(
            "SELECT COUNT(*) FROM shots WHERE missing = 0 AND kind <> 'image'",
            [],
            |row| row.get(0),
        )?;
        Ok(SidebarSummary {
            total,
            recordings,
            apps: counts(
                "SELECT app, COUNT(*) FROM shots WHERE missing = 0 AND app IS NOT NULL AND app <> ''
                 GROUP BY app ORDER BY app COLLATE NOCASE",
            )?,
            tags: counts(&format!(
                "SELECT min(tag), COUNT(DISTINCT shot_id) AS n FROM
                   (SELECT shot_id, tag FROM shot_tags UNION ALL SELECT shot_id, tag FROM shot_ai_tags)
                 WHERE shot_id IN (SELECT id FROM shots WHERE missing = 0)
                 GROUP BY folded(tag) ORDER BY n DESC, min(tag) COLLATE NOCASE LIMIT {SIDEBAR_TAGS}"
            ))?,
        })
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn library_search(
    query: SearchQuery,
    offset: u32,
    limit: u32,
    state: State<'_, LibraryState>,
) -> Result<SearchPage, String> {
    state
        .lock()
        .search(&query, offset, limit)
        .map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn library_sidebar(state: State<'_, LibraryState>) -> Result<SidebarSummary, String> {
    state.lock().sidebar().map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn library_filter_options(state: State<'_, LibraryState>) -> Result<FilterOptions, String> {
    state.lock().filter_options().map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        capture::{CaptureMode, Foreground, ORIGINALS_DIR, save_capture},
        library::{AiDescription, LibraryError, ShotText},
        ocr::{
            tests::{FIXTURE_WORD, engine, fixture_png},
            with_codes,
        },
    };
    use chrono::{DateTime, Local, TimeZone};
    use image::{Rgba, RgbaImage};
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    use tempfile::TempDir;
    use unicode_normalization::UnicodeNormalization;

    fn day(day: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 3, day, 9, 0, 0).unwrap()
    }

    fn shoot(folder: &Path, when: DateTime<Local>, app: &str, title: &str) -> PathBuf {
        let image = RgbaImage::from_pixel(8, 8, Rgba([200, 200, 200, 255]));
        let foreground = Foreground {
            app: Some(app.into()),
            window_title: Some(title.into()),
        };
        save_capture(
            &crate::media::SaveDestination::flat(folder),
            &image,
            CaptureMode::Region,
            &foreground,
            None,
            when,
        )
        .unwrap()
        .path
    }

    fn ids(page: &SearchPage) -> Vec<i64> {
        page.hits.iter().map(|hit| hit.shot.id).collect()
    }

    fn words(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            ..SearchQuery::default()
        }
    }

    fn sample(dir: &Path) -> (Library, [i64; 3]) {
        let mut library = Library::open_in_memory().unwrap();
        let a = library
            .add_capture(&shoot(dir, day(1), "firefox", "Pricing page"))
            .unwrap()
            .id;
        let b = library
            .add_capture(&shoot(dir, day(2), "code", "main.rs"))
            .unwrap()
            .id;
        let c = library
            .add_capture(&shoot(dir, day(3), "firefox", "Login form"))
            .unwrap()
            .id;
        (library, [a, b, c])
    }

    #[test]
    fn vowels_count_and_decomposed_text_is_found() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open_in_memory().unwrap();
        let mut add = |second: u32, text: &str| {
            let png = dir.path().join(format!("{second}.png"));
            image::RgbaImage::new(4, 4).save(&png).unwrap();
            let shot = library.add_capture(&png).unwrap();
            library.set_ocr_text(shot.id, text).unwrap();
            shot.id
        };
        let hindi = add(1, "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940} text");
        let other_hindi = add(2, "\u{939}\u{93e}\u{928}\u{941}\u{926}\u{947} text");
        let thai = add(3, "\u{e1b}\u{e35}\u{e43}\u{e2b}\u{e21}\u{e48}");
        let other_thai = add(4, "\u{e1b}\u{e39}\u{e43}\u{e2b}\u{e21}\u{e49}");
        let korean = add(
            5,
            &"\u{d55c}\u{ae00} \u{ac00}\u{ac01}"
                .nfd()
                .collect::<String>(),
        );
        let japanese = add(6, "\u{304b}\u{3099}\u{30d5}\u{309a}");
        let accent = add(7, "cafe\u{301} sun\u{2600}\u{fe0f}shine");
        let found = |text: &str| {
            let query = SearchQuery {
                text: text.into(),
                ..Default::default()
            };
            let hits = library.search(&query, 0, 50).unwrap().hits;
            hits.iter().map(|hit| hit.shot.id).collect::<Vec<_>>()
        };
        assert_eq!(found("\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940}"), [hindi]);
        assert_eq!(found("\u{939}\u{93f}"), [hindi]);
        assert_eq!(found("\u{939}\u{93e}\u{928}"), [other_hindi]);
        assert_eq!(found("\u{e1b}\u{e35}"), [thai]);
        assert_eq!(found("\u{e1b}\u{e39}\u{e43}"), [other_thai]);
        assert_eq!(found("\u{d55c}\u{ae00}"), [korean]);
        assert_eq!(found(&"\u{ac00}".nfd().collect::<String>()), [korean]);
        assert_eq!(found("\u{304c}\u{30d7}"), [japanese]);
        for text in [
            "caf\u{e9}",
            "cafe",
            "cafe\u{301}",
            "shine",
            "sun\u{2600}\u{fe0f}",
        ] {
            assert_eq!(found(text), [accent], "{text}");
        }
    }

    #[test]
    fn search_narrows_to_captures_or_recordings_and_the_sidebar_counts_them() {
        let dir = tempfile::TempDir::new().unwrap();
        let recordings = dir.path().join(crate::record::RECORDINGS_DIR);
        std::fs::create_dir_all(&recordings).unwrap();
        std::fs::write(recordings.join("a.mp4"), b"x").unwrap();
        std::fs::write(recordings.join("b.mp4"), b"y").unwrap();
        let mut library = Library::open_in_memory().unwrap();
        library.rescan(dir.path()).unwrap();
        let png = dir.path().join("shot.png");
        image::RgbaImage::new(4, 4).save(&png).unwrap();
        library.add_capture(&png).unwrap();

        let count = |kind: Option<&str>| {
            let query = SearchQuery {
                kind: kind.map(str::to_owned),
                ..SearchQuery::default()
            };
            library.search(&query, 0, 10).unwrap().total
        };
        assert_eq!(count(None), 3);
        assert_eq!(count(Some("image")), 1);
        assert_eq!(count(Some("recording")), 2);
        let sidebar = library.sidebar().unwrap();
        assert_eq!((sidebar.total, sidebar.recordings), (3, 2));
    }

    #[test]
    fn typed_words_become_quoted_prefix_queries() {
        assert_eq!(fts_query("  "), None);
        assert_eq!(fts_query("- \"\" ()"), None);
        assert_eq!(fts_query("inv 2026"), Some("\"inv\"* \"2026\"*".to_owned()));
        assert_eq!(
            fts_query("a\"b OR NEAR(x"),
            Some("\"ab\"* \"OR\"* \"NEAR(x\"*".to_owned())
        );
    }

    #[test]
    fn a_pasted_page_becomes_a_short_query() {
        assert_eq!(
            fts_query("w wo word wo word w words other"),
            Some("\"words\"* \"other\"*".to_owned())
        );
        let page: String = (0..5_000).map(|n| format!("{n}x ")).collect();
        assert_eq!(fts_query(&page).unwrap().matches("\"*").count(), MAX_WORDS);
        let sentence = "\u{91d1}".repeat(50_000);
        assert_eq!(
            fts_query(&sentence).unwrap().matches('\u{91d1}').count(),
            MAX_WORD_CHARS
        );
    }

    #[test]
    fn snippets_split_into_highlighted_parts() {
        let raw = format!("…order {HIT_START}pine{HIT_END}apple\ntoday");
        assert_eq!(
            parse_snippet(&raw),
            vec![
                SnippetPart {
                    text: "…order ".into(),
                    hit: false
                },
                SnippetPart {
                    text: "pine".into(),
                    hit: true
                },
                SnippetPart {
                    text: "apple today".into(),
                    hit: false
                },
            ]
        );
    }

    #[test]
    fn words_match_metadata_as_prefixes() {
        let dir = TempDir::new().unwrap();
        let (library, [a, b, c]) = sample(dir.path());

        let page = library.search(&words("fire"), 0, 10).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.hits.len(), 2);
        assert!(ids(&page).contains(&a) && ids(&page).contains(&c));
        assert_eq!(page.hits[0].field, Some(MatchField::App));

        let page = library.search(&words("LOG"), 0, 10).unwrap();
        assert_eq!(ids(&page), vec![c]);
        assert_eq!(page.hits[0].field, Some(MatchField::WindowTitle));
        assert!(
            page.hits[0]
                .snippet
                .iter()
                .any(|part| part.hit && part.text == "Login")
        );

        assert_eq!(
            ids(&library.search(&words("firefox pric"), 0, 10).unwrap()),
            vec![a]
        );
        assert_eq!(
            library.search(&words("firefox main"), 0, 10).unwrap().total,
            0
        );
        assert_eq!(library.search(&words("efox"), 0, 10).unwrap().total, 0);
        assert_eq!(library.search(&words("\"main OR"), 0, 10).unwrap().total, 0);
        assert_eq!(
            ids(&library.search(&words("main.rs"), 0, 10).unwrap()),
            vec![b]
        );
    }

    fn shown(hit: &SearchHit) -> String {
        hit.snippet
            .iter()
            .map(|part| {
                if part.hit {
                    format!("[{}]", part.text)
                } else {
                    part.text.clone()
                }
            })
            .collect()
    }

    #[test]
    fn a_word_inside_a_sentence_written_without_spaces_is_found() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, c]) = sample(dir.path());
        library
            .set_notes(a, "請求書の合計金額は五千円です")
            .unwrap();
        library
            .set_ocr_text(b, "日 本 語 設 定\nプリンターが見つかりません")
            .unwrap();
        library.set_tags(c, &["การตั้งค่า".into()]).unwrap();
        for (text, id) in [
            ("請求書", a),
            ("金額", a),
            ("合計 五千", a),
            ("です", a),
            ("日本語", b),
            ("設定", b),
            ("見つかり", b),
            ("ตั้งค่า", c),
        ] {
            assert_eq!(
                ids(&library.search(&words(text), 0, 10).unwrap()),
                vec![id],
                "{text}"
            );
        }
        for text in ["額金", "金の額", "求書は"] {
            assert_eq!(
                library.search(&words(text), 0, 10).unwrap().total,
                0,
                "{text}"
            );
        }

        let page = library.search(&words("金額"), 0, 10).unwrap();
        assert_eq!(page.hits[0].field, Some(MatchField::Notes));
        assert_eq!(shown(&page.hits[0]), "請求書の合計[金額]は五千円です");
        let whole = library
            .search(&words("請求書の合計金額は五千円です"), 0, 10)
            .unwrap();
        assert_eq!(shown(&whole.hits[0]), "[請求書の合計金額は五千円です]");
        assert_eq!(
            library.get(a).unwrap().notes,
            "請求書の合計金額は五千円です"
        );
    }

    #[test]
    fn upgrading_a_schema_6_library_rebuilds_its_index_for_unspaced_text() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("library.db");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            for migration in &crate::library::MIGRATIONS[..6] {
                conn.execute_batch(migration).unwrap();
            }
            conn.execute_batch(
                "INSERT INTO shots (id, path, thumb_path, captured_at, app, notes, ocr_text, ocr_state)
                 VALUES (1, '/a.png', '/a.png', 0, 'firefox', '請求書の合計金額は五千円です', '日 本 語', 1),
                        (2, '/b.png', '/b.png', 0, 'code', 'quarterly numbers', NULL, 0);
                 INSERT INTO shot_tags (shot_id, tag) VALUES (1, '経理部'), (2, 'finance');
                 INSERT INTO shot_ai_tags (shot_id, tag) VALUES (2, '月次報告');",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 6).unwrap();
        }
        let mut library = Library::open(&db).unwrap();
        for (text, id) in [
            ("金額", 1),
            ("本語", 1),
            ("理部", 1),
            ("firefox", 1),
            ("quarter", 2),
            ("finance", 2),
            ("報告", 2),
        ] {
            assert_eq!(
                ids(&library.search(&words(text), 0, 10).unwrap()),
                vec![id],
                "{text}"
            );
        }
        library.set_notes(1, "領収書").unwrap();
        library.set_tags(1, &["人事部".into()]).unwrap();
        for (text, total) in [("金額", 0), ("収書", 1), ("理部", 0), ("事部", 1)] {
            assert_eq!(
                library.search(&words(text), 0, 10).unwrap().total,
                total,
                "{text}"
            );
        }
        library.delete(1).unwrap();
        assert_eq!(library.search(&words("収書"), 0, 10).unwrap().total, 0);
        let rows: i64 = library
            .connection()
            .query_row("SELECT COUNT(*) FROM shots_fts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn no_words_lists_newest_first_without_snippets() {
        let dir = TempDir::new().unwrap();
        let (library, [a, b, c]) = sample(dir.path());
        let page = library.search(&SearchQuery::default(), 0, 10).unwrap();
        assert_eq!(ids(&page), vec![c, b, a]);
        assert!(
            page.hits
                .iter()
                .all(|hit| hit.field.is_none() && hit.snippet.is_empty())
        );

        let page = library.search(&SearchQuery::default(), 1, 1).unwrap();
        assert_eq!((ids(&page), page.offset, page.total), (vec![b], 1, 3));
    }

    #[test]
    fn filters_narrow_by_date_app_and_tag() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, c]) = sample(dir.path());
        library.set_tags(a, &["Receipts".into()]).unwrap();
        library
            .set_tags(b, &["receipts".into(), "work".into()])
            .unwrap();

        let by_app = SearchQuery {
            app: Some("firefox".into()),
            ..SearchQuery::default()
        };
        assert_eq!(ids(&library.search(&by_app, 0, 10).unwrap()), vec![c, a]);

        let by_date = SearchQuery {
            from: Some(day(2).timestamp_millis()),
            to: Some(day(3).timestamp_millis()),
            ..SearchQuery::default()
        };
        assert_eq!(ids(&library.search(&by_date, 0, 10).unwrap()), vec![b]);

        let by_tag = SearchQuery {
            tag: Some("RECEIPTS".into()),
            ..SearchQuery::default()
        };
        assert_eq!(ids(&library.search(&by_tag, 0, 10).unwrap()), vec![b, a]);

        library.set_tags(a, &["Über".into()]).unwrap();
        library.set_tags(b, &["über".into()]).unwrap();
        let umlauts = SearchQuery {
            tag: Some("ÜBER".into()),
            ..SearchQuery::default()
        };
        assert_eq!(ids(&library.search(&umlauts, 0, 10).unwrap()), vec![b, a]);
        assert_eq!(library.filter_options().unwrap().tags, vec!["Über"]);
        let sidebar = library.sidebar().unwrap().tags;
        assert_eq!(
            sidebar
                .iter()
                .map(|tag| (tag.name.as_str(), tag.count))
                .collect::<Vec<_>>(),
            vec![("Über", 2)]
        );
        library.set_tags(a, &["Receipts".into()]).unwrap();
        library
            .set_tags(b, &["receipts".into(), "work".into()])
            .unwrap();

        let combined = SearchQuery {
            text: "pricing".into(),
            app: Some("firefox".into()),
            tag: Some("receipts".into()),
            from: Some(day(1).timestamp_millis()),
            to: None,
            category: None,
            kind: None,
        };
        let page = library.search(&combined, 0, 10).unwrap();
        assert_eq!((ids(&page), page.total), (vec![a], 1));
        assert_eq!(page.hits[0].shot.tags, vec!["Receipts"]);

        let empty = SearchQuery {
            app: Some(String::new()),
            tag: Some(String::new()),
            ..SearchQuery::default()
        };
        assert_eq!(library.search(&empty, 0, 10).unwrap().total, 3);
    }

    #[test]
    fn the_index_follows_tag_note_ocr_edits_and_deletes() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, _]) = sample(dir.path());
        let count =
            |library: &Library, text: &str| library.search(&words(text), 0, 10).unwrap().total;

        library.set_tags(a, &["invoices".into()]).unwrap();
        assert_eq!(count(&library, "invoice"), 1);
        assert_eq!(
            library.search(&words("invoice"), 0, 10).unwrap().hits[0].field,
            Some(MatchField::Tags)
        );
        library.set_tags(a, &["design".into()]).unwrap();
        assert_eq!(count(&library, "invoice"), 0);
        assert_eq!(count(&library, "design"), 1);

        library.set_notes(b, "Staging login timeout").unwrap();
        assert_eq!(count(&library, "timeout"), 1);
        library.set_notes(b, "fixed").unwrap();
        assert_eq!(count(&library, "timeout"), 0);

        library.set_ocr_text(b, "Total due 42 EUR").unwrap();
        let page = library.search(&words("due"), 0, 10).unwrap();
        assert_eq!(ids(&page), vec![b]);
        assert_eq!(page.hits[0].field, Some(MatchField::Text));

        let path = library.get(b).unwrap().path;
        library.add_capture(&path).unwrap();
        assert_eq!(count(&library, "due"), 1);

        library.delete(a).unwrap();
        assert_eq!(count(&library, "design"), 0);
        library.delete(b).unwrap();
        assert_eq!(count(&library, "due"), 0);
        let rows: i64 = library
            .connection()
            .query_row("SELECT COUNT(*) FROM shots_fts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn rescan_drops_index_rows_of_vanished_files() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, _, _]) = sample(dir.path());
        library.set_ocr_text(a, "quarterly report").unwrap();
        fs::remove_file(library.get(a).unwrap().path).unwrap();
        library.rescan(dir.path()).unwrap();
        assert_eq!(library.search(&words("quarterly"), 0, 10).unwrap().total, 0);
    }

    #[test]
    fn upgrading_an_older_library_indexes_existing_shots() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("library.db");
        let png = shoot(dir.path(), day(1), "firefox", "Pricing page");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(crate::library::MIGRATIONS[0]).unwrap();
            conn.execute(
                "INSERT INTO shots (id, path, thumb_path, captured_at, app, window_title, notes)
                 VALUES (1, ?1, ?2, 0, 'firefox', 'Pricing page', 'quarterly numbers')",
                [
                    png.to_string_lossy().into_owned(),
                    png.to_string_lossy().into_owned(),
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO shot_tags (shot_id, tag) VALUES (1, 'finance')",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
        }
        let library = Library::open(&db).unwrap();
        for word in ["quarterly", "finance", "pricing", "firefox"] {
            assert_eq!(
                library.search(&words(word), 0, 10).unwrap().total,
                1,
                "{word}"
            );
        }
        assert_eq!(library.pending_ocr_count().unwrap(), 1);
    }

    #[test]
    fn upgrading_a_schema_2_library_keeps_its_index_and_queues_shots_for_ai() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("library.db");
        let png = shoot(dir.path(), day(1), "firefox", "Pricing page");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            for migration in &crate::library::MIGRATIONS[..2] {
                conn.execute_batch(migration).unwrap();
            }
            conn.execute(
                "INSERT INTO shots (id, path, thumb_path, captured_at, app, window_title, notes,
                                    ocr_text, ocr_state)
                 VALUES (1, ?1, ?2, 0, 'firefox', 'Pricing page', 'quarterly numbers',
                         'Total due 42 EUR', 1)",
                [
                    png.to_string_lossy().into_owned(),
                    png.to_string_lossy().into_owned(),
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO shot_tags (shot_id, tag) VALUES (1, 'finance')",
                [],
            )
            .unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let mut library = Library::open(&db).unwrap();
        assert_eq!(
            library.schema_version().unwrap(),
            crate::library::MIGRATIONS.len() as i64
        );
        for word in ["quarterly", "finance", "pricing", "firefox", "due"] {
            assert_eq!(
                library.search(&words(word), 0, 10).unwrap().total,
                1,
                "{word}"
            );
        }
        let shot = library.get(1).unwrap();
        assert_eq!(shot.tags, vec!["finance"]);
        assert_eq!(
            (shot.ai_description, shot.ai_category, shot.ai_tags.len()),
            (None, None, 0)
        );
        assert_eq!(library.ai_state(1).unwrap(), crate::library::AI_WAITING);
        assert_eq!(library.next_for_ai().unwrap().unwrap().id, 1);
        assert_eq!(
            library.next_for_ai().unwrap().unwrap().ocr_text.as_deref(),
            Some("Total due 42 EUR")
        );

        library.set_notes(1, "monthly").unwrap();
        assert_eq!(library.search(&words("quarterly"), 0, 10).unwrap().total, 0);
        assert_eq!(library.search(&words("monthly"), 0, 10).unwrap().total, 1);
        library
            .set_ai_description(1, &described("A pricing table for Acme plans."), "m")
            .unwrap();
        assert_eq!(library.search(&words("acme"), 0, 10).unwrap().total, 1);
        let rows: i64 = library
            .connection()
            .query_row("SELECT COUNT(*) FROM shots_fts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    fn described(description: &str) -> AiDescription {
        AiDescription {
            description: description.into(),
            category: "browser".into(),
            tags: vec!["pricing".into(), "Saas Plans".into()],
        }
    }

    #[test]
    fn descriptions_and_ai_tags_are_searched() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, _]) = sample(dir.path());
        library
            .set_ai_description(
                a,
                &AiDescription {
                    description: "A checkout page showing an unpaid invoice.".into(),
                    category: "receipt".into(),
                    tags: vec!["Invoice".into(), "stripe".into()],
                },
                "qwen3-vl:4b",
            )
            .unwrap();
        library
            .set_ai_description(
                b,
                &AiDescription {
                    description: "Rust code with a borrow checker error.".into(),
                    category: "code".into(),
                    tags: vec!["rust".into(), "lifetimes".into()],
                },
                "qwen3-vl:4b",
            )
            .unwrap();

        let page = library.search(&words("unpai"), 0, 10).unwrap();
        assert_eq!(ids(&page), vec![a]);
        assert_eq!(page.hits[0].field, Some(MatchField::Description));
        assert!(
            page.hits[0]
                .snippet
                .iter()
                .any(|part| part.hit && part.text == "unpaid")
        );
        assert_eq!(page.hits[0].shot.ai_tags, vec!["Invoice", "stripe"]);
        assert_eq!(page.hits[0].shot.ai_category.as_deref(), Some("receipt"));

        let page = library.search(&words("lifetime"), 0, 10).unwrap();
        assert_eq!(ids(&page), vec![b]);
        assert_eq!(page.hits[0].field, Some(MatchField::Tags));

        library
            .set_ai_description(b, &described("A terminal."), "llava")
            .unwrap();
        assert_eq!(library.search(&words("borrow"), 0, 10).unwrap().total, 0);
        assert_eq!(library.search(&words("lifetimes"), 0, 10).unwrap().total, 0);
        assert_eq!(library.search(&words("saas"), 0, 10).unwrap().total, 1);

        library.clear_ai(a).unwrap();
        assert_eq!(library.search(&words("unpaid"), 0, 10).unwrap().total, 0);
        assert_eq!(library.search(&words("stripe"), 0, 10).unwrap().total, 0);

        library.delete(b).unwrap();
        let rows: i64 = library
            .connection()
            .query_row("SELECT COUNT(*) FROM shots_fts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 2);
        let ai_tags: i64 = library
            .connection()
            .query_row("SELECT COUNT(*) FROM shot_ai_tags", [], |row| row.get(0))
            .unwrap();
        assert_eq!(ai_tags, 0);
    }

    #[test]
    fn category_and_tag_filters_cover_ai_fields() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, c]) = sample(dir.path());
        library
            .set_ai_description(
                a,
                &AiDescription {
                    description: "An invoice.".into(),
                    category: "receipt".into(),
                    tags: vec!["finance".into()],
                },
                "m",
            )
            .unwrap();
        library
            .set_ai_description(b, &described("Code."), "m")
            .unwrap();
        library.set_tags(c, &["Finance".into()]).unwrap();

        let by_category = |category: &str| SearchQuery {
            category: Some(category.into()),
            ..SearchQuery::default()
        };
        assert_eq!(
            ids(&library.search(&by_category("receipt"), 0, 10).unwrap()),
            vec![a]
        );
        assert_eq!(
            ids(&library.search(&by_category("browser"), 0, 10).unwrap()),
            vec![b]
        );
        assert_eq!(library.search(&by_category("rec"), 0, 10).unwrap().total, 0);
        assert_eq!(
            library
                .search(&by_category("Receipt"), 0, 10)
                .unwrap()
                .total,
            0
        );
        assert_eq!(library.search(&by_category(""), 0, 10).unwrap().total, 3);

        let by_tag = |tag: &str| SearchQuery {
            tag: Some(tag.into()),
            ..SearchQuery::default()
        };
        assert_eq!(
            ids(&library.search(&by_tag("FINANCE"), 0, 10).unwrap()),
            vec![c, a]
        );
        assert_eq!(
            ids(&library.search(&by_tag("saas plans"), 0, 10).unwrap()),
            vec![b]
        );

        let combined = SearchQuery {
            text: "invoice".into(),
            category: Some("receipt".into()),
            tag: Some("finance".into()),
            ..SearchQuery::default()
        };
        assert_eq!(ids(&library.search(&combined, 0, 10).unwrap()), vec![a]);

        let options = library.filter_options().unwrap();
        assert_eq!(options.categories, vec!["browser", "receipt"]);
        assert_eq!(options.tags, vec!["Finance", "pricing", "Saas Plans"]);
        assert_eq!(
            serde_json::to_value(&options).unwrap()["categories"],
            serde_json::json!(["browser", "receipt"])
        );
        assert_eq!(
            serde_json::to_value(MatchField::Description).unwrap(),
            serde_json::json!("description")
        );
    }

    #[test]
    fn shots_serialize_their_ai_fields_for_the_frontend() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, _]) = sample(dir.path());
        library
            .set_ai_description(a, &described("A pricing table."), "m")
            .unwrap();
        let json = serde_json::to_value(library.get(a).unwrap()).unwrap();
        assert_eq!(json["aiDescription"], "A pricing table.");
        assert_eq!(json["aiCategory"], "browser");
        assert_eq!(json["aiTags"], serde_json::json!(["pricing", "Saas Plans"]));
        let json = serde_json::to_value(library.get(b).unwrap()).unwrap();
        assert_eq!(json["aiDescription"], serde_json::Value::Null);
        assert_eq!(json["aiCategory"], serde_json::Value::Null);
        assert_eq!(json["aiTags"], serde_json::json!([]));
        let query: SearchQuery = serde_json::from_str(r#"{"text": "x", "tag": "y"}"#).unwrap();
        assert_eq!(query.category, None);
        let query: SearchQuery = serde_json::from_str(r#"{"category": "code"}"#).unwrap();
        assert_eq!(query.category.as_deref(), Some("code"));
    }

    #[test]
    fn the_ai_queue_waits_for_ocr_and_runs_newest_first() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, c]) = sample(dir.path());
        assert!(library.next_for_ai().unwrap().is_none());
        library.set_ocr_text(a, "older").unwrap();
        library.mark_ocr_failed(b).unwrap();
        let job = library.next_for_ai().unwrap().unwrap();
        assert_eq!((job.id, job.ocr_text), (b, None));
        assert_eq!(job.app.as_deref(), Some("code"));
        assert_eq!(job.window_title.as_deref(), Some("main.rs"));
        library.mark_ai_failed(b).unwrap();
        let job = library.next_for_ai().unwrap().unwrap();
        assert_eq!((job.id, job.ocr_text.as_deref()), (a, Some("older")));
        library.set_ocr_text(c, "").unwrap();
        assert_eq!(library.next_for_ai().unwrap().unwrap().id, c);
        let counts = library.ai_counts().unwrap();
        assert_eq!((counts.done, counts.total), (1, 3));
        assert_eq!(library.skip_waiting_ai().unwrap(), 2);
        assert!(library.next_for_ai().unwrap().is_none());
        let counts = library.ai_counts().unwrap();
        assert_eq!((counts.done, counts.total), (1, 1));
    }

    #[test]
    fn filter_options_list_apps_and_tags_once() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, _]) = sample(dir.path());
        library.set_tags(a, &["Work".into(), "bug".into()]).unwrap();
        library.set_tags(b, &["work".into()]).unwrap();
        let options = library.filter_options().unwrap();
        assert_eq!(options.apps, vec!["code", "firefox"]);
        assert_eq!(options.tags.len(), 2);
        assert_eq!(options.tags[0], "bug");
        assert!(options.tags[1].eq_ignore_ascii_case("work"));
    }

    #[test]
    fn ai_tags_are_filter_options_and_can_be_removed_one_at_a_time() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, _]) = sample(dir.path());
        library.set_tags(a, &["Rust".into()]).unwrap();
        library
            .set_ai_description(
                b,
                &AiDescription {
                    description: "Rust code with a borrow checker error.".into(),
                    category: "code".into(),
                    tags: vec!["rust".into(), "cargo".into()],
                },
                "qwen3-vl:4b",
            )
            .unwrap();
        let options = library.filter_options().unwrap();
        assert_eq!(options.tags.len(), 2);
        assert_eq!(options.tags[0], "cargo");
        assert!(options.tags[1].eq_ignore_ascii_case("rust"));

        let shot = library.remove_ai_tag(b, "CARGO").unwrap();
        assert_eq!(shot.ai_tags, vec!["rust"]);
        assert_eq!(
            shot.ai_description.as_deref(),
            Some("Rust code with a borrow checker error.")
        );
        assert_eq!(library.search(&words("cargo"), 0, 10).unwrap().total, 0);
        assert!(matches!(
            library.remove_ai_tag(999, "rust"),
            Err(LibraryError::NotFound(999))
        ));
    }

    #[test]
    fn the_sidebar_counts_apps_and_the_most_used_tags() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, c]) = sample(dir.path());
        library.set_tags(a, &["rust".into()]).unwrap();
        library.set_tags(b, &["Rust".into(), "web".into()]).unwrap();
        library
            .set_ai_description(
                c,
                &AiDescription {
                    description: "x".into(),
                    category: "code".into(),
                    tags: vec!["rust".into()],
                },
                "m",
            )
            .unwrap();
        let summary = library.sidebar().unwrap();
        assert_eq!(summary.total, 3);
        let apps: Vec<(&str, u32)> = summary
            .apps
            .iter()
            .map(|app| (app.name.as_str(), app.count))
            .collect();
        assert_eq!(apps, vec![("code", 1), ("firefox", 2)]);
        assert_eq!(summary.tags[0].count, 3);
        assert!(summary.tags[0].name.eq_ignore_ascii_case("rust"));
        assert_eq!(
            summary.tags[1],
            NameCount {
                name: "web".into(),
                count: 1
            }
        );
    }

    #[test]
    fn the_ocr_queue_runs_newest_first_and_skips_unreadable_files() {
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, c]) = sample(dir.path());
        assert_eq!(library.pending_ocr_count().unwrap(), 3);
        assert_eq!(library.next_for_ocr().unwrap().unwrap().id, c);
        library.set_ocr_text(c, "").unwrap();
        assert_eq!(library.next_for_ocr().unwrap().unwrap().id, b);
        library.mark_ocr_failed(b).unwrap();
        assert_eq!(library.next_for_ocr().unwrap().unwrap().id, a);
        assert_eq!(library.pending_ocr_count().unwrap(), 1);
        assert_eq!(library.ocr_text(c).unwrap().as_deref(), Some(""));
        assert_eq!(library.ocr_text(a).unwrap(), None);
    }

    #[test]
    fn a_word_only_in_the_image_is_found_after_ocr() {
        let dir = TempDir::new().unwrap();
        let originals = dir.path().join(ORIGINALS_DIR);
        fs::create_dir_all(&originals).unwrap();
        let png = originals.join("Grab-it 2026-03-07 09-00-00.png");
        fs::copy(fixture_png(), &png).unwrap();

        let mut library = Library::open_in_memory().unwrap();
        let shot = library.add_capture(&png).unwrap();
        let prefix = &FIXTURE_WORD[..5];
        assert_eq!(library.search(&words(prefix), 0, 10).unwrap().total, 0);

        let job = library.next_for_ocr().unwrap().unwrap();
        assert_eq!(job.id, shot.id);
        let (lines, _) = engine().read_capture(&job.path).unwrap();
        library
            .set_ocr_text(job.id, &crate::ocr::lines_text(&lines))
            .unwrap();

        let page = library.search(&words(prefix), 0, 10).unwrap();
        assert_eq!(ids(&page), vec![shot.id]);
        let hit = &page.hits[0];
        assert_eq!(hit.field, Some(MatchField::Text));
        let highlighted: String = hit
            .snippet
            .iter()
            .filter(|part| part.hit)
            .map(|part| part.text.to_lowercase())
            .collect();
        assert_eq!(highlighted, FIXTURE_WORD);
        assert!(library.next_for_ocr().unwrap().is_none());
    }

    #[test]
    fn a_capture_is_found_by_the_values_of_its_codes() {
        use crate::codes::{
            decode,
            tests::{canvas, draw},
        };
        use rxing::BarcodeFormat;
        let dir = TempDir::new().unwrap();
        let (mut library, [a, b, _]) = sample(dir.path());
        let mut image = canvas(1100, 420);
        let qr = draw(
            "https://tickets.example.com/zanzibar",
            BarcodeFormat::QR_CODE,
            260,
            260,
        );
        let bar = draw("SKU 77123", BarcodeFormat::CODE_128, 440, 140);
        image::imageops::overlay(&mut image, &qr, 40, 60);
        image::imageops::overlay(&mut image, &bar, 600, 120);
        let codes = decode(&image);
        assert_eq!(codes.len(), 2, "decoded {codes:?}");
        library
            .set_ocr_text(a, &with_codes("Scan to board", &codes))
            .unwrap();
        library.set_ocr_text(b, "Nothing to scan here").unwrap();

        for typed in ["zanzib", "tickets.example", "77123", "board"] {
            let page = library.search(&words(typed), 0, 10).unwrap();
            assert_eq!(ids(&page), vec![a], "searching {typed:?}");
            assert_eq!(page.hits[0].field, Some(MatchField::Text));
        }
        assert_eq!(
            library.text(a).unwrap(),
            ShotText::Read {
                text: "Scan to board\nhttps://tickets.example.com/zanzibar\nSKU 77123".into()
            }
        );
    }
}
