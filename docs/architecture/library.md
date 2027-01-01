# Library

This covers the capture database and its window, thumbnails, search, cleanup, text recognition (OCR) and codes. Descriptions made by a vision model are in [ai.md](ai.md), face detection is in [image-editor.md](image-editor.md#blur-private-details), how recordings join the Library is in [recording.md](recording.md), and the files beside each capture are in [capture.md](capture.md).

## Files

Rust paths are under `src/grab-it/src-tauri/`, frontend paths under `src/grab-it/src/`.

| Path | What it owns |
| --- | --- |
| `src/library.rs` | `library.db`: migrations, rows, rescans, thumbnails, rename, duplicate, delete, export and the `library_*` commands |
| `src/picture.rs` | Opening a picture, for every part of the app |
| `src/search.rs` | Full-text search, filters, snippets and the sidebar's counts |
| `src/storage.rs` | Sizes by kind, disk space and cleanup |
| `src/ocr.rs` | The OCR queue, engine choice, `lines_text`, `store_text` and the ocrs fallback |
| `src/away.rs` | When the text and AI queues try a file again that could not be reached |
| `src/ocr_vision.rs`, `src/ocr_windows.rs` | The system engines on macOS and Windows |
| `src/ocr_tiles.rs` | Reading a large image in tiles, and joining what they found |
| `src/clear_background.rs` | Putting a picture with clear parts on white or black before it is read |
| `src/codes.rs` | QR codes and barcodes |
| `ocr-models/` | The bundled ocrs models with their licence and checksums |
| `library/LibraryWindow.tsx` | The window: grid, filters, details, selection and bulk actions |
| `library/api.ts` | Command wrappers, events, dates and labels |
| `library/thumbnails.ts`, `library/finished.ts` | Loading and drawing thumbnails; copying and pinning with edits |
| `library/ShotMenu.tsx`, `library/storage.tsx` | The right-click menu; the Storage popover and Clean up dialog |

## Database

- `library.db` is in the app data directory. Each capture or recording is one row in `shots`, keyed by its canonical full path so that every spelling of a path finds the same row. A linked file is keyed by the link itself (`canonical`, see [Links](#links)).
- The files are the source of truth for what exists. A rescan adds rows for new files and hides rows whose file it cannot find (see [Missing files](#missing-files)). Tags, notes, the Keep forever star, OCR text and AI descriptions exist only in the database.
- Changing the save folder leaves older captures and their rows where they are.
- `MIGRATIONS` is append-only and tracked by `PRAGMA user_version`; see [saved data](../standards/saved-data.md). The current steps are: 1 shots and tags, 2 OCR text and the search index, 3 AI descriptions, 4 recordings, 5 `keep`, 6 `ocr_words`, 7 `missing`, 8 `modified_at`, 9 the index rebuilt for scripts without spaces, 10 `last_shot`, 11 the index rebuilt with vowel signs, 12 the index wiping what it deletes.
- **A row's id is never used again.** Pins, open windows and the OCR and AI queues hold ids while they work, so a reused one would hand them another capture. `last_shot` holds the highest id ever given, kept by a trigger, and `insert_prepared` takes the next. SQLite's `AUTOINCREMENT` would do the same, but only after copying `shots` into a new table.
- When the database cannot be opened, or a newer Grab-it wrote it (`LibraryError::TooNew`), `open_for_app` uses an in-memory library for that run. Captures still work, but tags and notes made then are lost. Cleanup refuses to run, because this library does not know what is starred, tagged or noted (`is_temporary`). `LibraryState::unopened` keeps which of the two it was, and the window shows it in a banner that stays, because an empty-looking Library gives no other sign and notes added then are lost. The file itself is left as it is.
- `ocr_state` is 0 waiting, 1 read, 2 failed. `ai_state` is 0 waiting, 1 described, 2 failed, 3 skipped. The queries spell these numbers out.
- A recording is inserted as read with no text and skipped by AI. The OCR and AI queue queries also require `kind = 'image'`.
- Adding a known path again (`insert_prepared`) refreshes its metadata and keeps its tags, notes, text and description. An unknown width, duration or size never overwrites a known one.
- `SHOT_COLUMNS`, `SHOT_COLUMN_COUNT` and the indexes in `shot_from_row` change together, because search appends its snippet columns after them.

### Locking and threads

- `LibraryState` is one mutex around the database. Decoding, file copies, thumbnails, OCR and AI requests run without it, so that the windows and new captures do not wait. Keep new file work outside the lock.
- A rescan therefore reads the rows (`known`), scans the files unlocked (`scan_files`), then writes (`apply`). `apply` checks every file and row again, so a capture saved or restored during the scan is neither added twice nor dropped.
- Commands that take the lock or touch files are `#[tauri::command(async)]`, which runs them off the main thread. `library_sidebar` and `library_filter_options` are the exception and run on the main thread.
- Commands that create a window (`library_open`, `library_pin`) are `async fn`, because creating one on the main thread inside a command deadlocks on Windows.
- `library_thumbnail`, `library_image`, `library_asset_image` and `library_save_thumbnail` carry raw bytes. They are in `BYTE_COMMANDS` in `lib.rs`, outside the generated bindings, so `api.ts` calls them with `invoke`.

### Opening a picture

- Captures, pictures from other apps and PNGs the page drew are opened through `picture.rs`, never with `image::open` or `image::load_from_memory`. The crate stops at 512 MiB of pixels, which a scrolling capture passes at 5120 × 26,214 px.
- `MAX_MEMORY` is 2 GiB, room for the longest scrolling capture (`stitch::MAX_LENGTH`) at 17,895 px wide. It stays a limit because a small broken file can claim any size, and the memory is set aside before the file is read.
- The format is read from the file, not from its name: pages often give a JPEG or WebP a name that ends in `.png`, and webviews go by the content too. Exporting one of those as PNG encodes it (`is_png`).
- A TIFF is turned into a PNG for a pin (`for_the_page`), because only WebKit on macOS shows one.
- **Colours are converted to sRGB as the picture is opened**, because everything that leaves `picture.rs` is written without a profile, and the page already shows pictures that way. An embedded ICC profile counts first, then a PNG's `gAMA` value, unless the file says it is sRGB or the value is within 1% of sRGB's own. A profile that cannot be read, or one for CMYK, leaves the colours as they are.
- JPG has no transparency, so export puts white behind clear parts (`on_white`), as the image editor does. The crate's own `to_rgb8` drops the transparency and shows the colour stored under it, usually black.

### Rescans

- A rescan runs at startup (on the cleanup thread, before the first cleanup), when the save folder changes and when ffmpeg becomes ready. The last one fills in the lengths of recordings found while ffmpeg was missing.
- It looks for PNGs in `originals/` and for non-empty MP4s and GIFs in `recordings/`, in each folder and its direct `YYYY-MM` children, whatever the save layout settings say. A symlink named like a month is not followed.
- The recording being made is left out (`record::is_unsaved`) until it is in the Library or discarded, because a rename or the Trash would take the file from under ffmpeg. This is asked after the files are read: a file with something in it belongs to a session that has already begun, and one that has ended by then is already in the Library or gone.
- Reading a large folder takes minutes, so new files are added about every `SHOW_FOUND_EVERY` while the rest are read. Only a file whose size no lost row has is added early, because any other may be a moved capture, which can be told only once every file is known. All of them go through `apply` again at the end, which skips those that are in.
- It also makes missing thumbnails and reads the file size of rows stored before sizes were recorded.
- A capture whose size or modified time differs from the row was changed in another app (`changed_file`). Its thumbnail, pixel size, text and word boxes are made again, because old boxes would put a blur in the wrong place. Its text is cleared, and it is described again, only when its size changed. With a new date alone the old text stays searchable until it is read again, since restoring a backup gives every file a new date and AI requests can cost money. A file that cannot be decoded is left for the next scan, as another app may still be writing it. Recordings are not compared.
- Rows from before migration 8 have no `modified_at`. The first scan notes it without treating the file as changed.
- Captures opened through **Open with…** or the default app are also compared when the main window gets the focus (`handed_out`, `find_changed`). Nothing says when the other app is done, and it may save more than once, so a capture is compared for 24 hours after it was last opened that way. Later changes wait for a rescan.
- A capture without a readable `meta.json` time uses its file's modified time, as every recording does.

### Moved and renamed files

- A disk that ignores capitals or the form of an accent finds a file under more than one spelling. `settle_spelling` compares each row's path with the folder listing and gives the row the spelling on disk. When two rows turn out to be one file, `take_over` merges their marks into the row with the right spelling and the other row goes. Without that, deleting the second row would delete the only file. A link and a file are never spellings of each other.
- `find_origins` matches files that are new to the Library with rows that lost their file, so that moving the save folder or renaming a file elsewhere keeps its star, tags, notes, text and description. Kind and size in bytes must be equal, and then:
  - two captures that both have a `meta.json` are the same only if their capture times are equal to the millisecond;
  - otherwise the modified times must be equal, or within two seconds when the file name is the same too, because some drives store coarse times. A time in whole seconds is not enough without the name.
- **A file that could belong to more than one row, and a row that could belong to more than one file, gets nothing.** Marks on the wrong file are worse than marks left on a hidden row. An equal name settles a tie, and a row lost in this scan goes before one hidden earlier.
- The marks are copied. The old row is deleted only when its file went missing in this scan and its folder can be reached. Otherwise it stays hidden, so that a drive or a Trash that gives the file back gives the marks back too. A later identical copy can then get them as well. That is one star too many on the same picture, while clearing them would let cleanup remove a starred original once its copy was deleted and its drive returned.

### Links

- A link to a file, put directly in `originals/` or `recordings/`, is listed at its own path. Its sidecars and thumbnail go beside the link. Delete, Trash, cleanup and rename therefore act on the link, and the file it points to, which is not in the save folder, is never touched. Links in month folders are not listed.
- On macOS a link goes to the Trash through `NSFileManager` instead of Finder, because that is known to move the link and not its file.
- A link to a capture that the Library already lists, in this save folder or an earlier one, is left out (`settle_links`). `is_own_capture` tells such a row by its `mode` and its folder.
- Earlier versions stored the path of the file instead, so that deleting the row deleted it. A rescan moves such a row to the link. It copies the edits (`copy_edits`) first, or the picture would show what the user blurred, and leaves the ones beside the file, which may not be Grab-it's to remove. If copying fails, the row stays as it is until the next scan.

### Missing files

- A row whose file cannot be found is hidden with `missing = 1`, not deleted, so that its star, tags and notes are there when the file is back. **Every query that lists, counts, queues or changes shots must leave out `missing` rows.** To the rest of the app they do not exist.
- A file is gone only when its `originals` or `recordings` folder can be reached and the file is not in it (`is_gone`). Otherwise its drive may be away, and the row keeps everything.
- A row whose file is gone, or was moved to the Trash, loses its text and AI description, so that nothing read from a deleted picture stays in the database. Its thumbnail goes too, unless a visible row uses it. `secure_delete` makes SQLite write zeros over what it deletes, and migration 12 makes the search index take words out at once instead of marking them deleted. That takes about 10 ms for each row, so a rescan that finds more than `MANY_GONE` files gone marks them first and then merges the index once (`optimize`), which wipes them together. Text deleted by versions before these may still be in free parts of the file. Only a `VACUUM` would clear it, and that rewrites the whole file while the app waits. A rescan then deletes the row unless it has a star, tag or note.
- On macOS the Trash is asked through Finder, because only then does the file have **Put Back**. macOS asks first whether Grab-it may control Finder. After **Don't Allow**, or any other error, `move_to_trash` uses `NSFileManager`, which needs no permission but may leave out **Put Back**.
- Delete, Trash and cleanup fail for a file that is neither there nor gone (`require_reachable`).
- Files that are back are found by a rescan, and by `find_returned` each time the main window gets the focus. It looks only at hidden rows, and asks once for each folder, because a network drive that is away can take seconds to answer.
- A new capture, a rename or a duplicate that takes a hidden row's path, in any spelling that reaches the same file, deletes that row, so that it never inherits another capture's marks. For the same reason a hidden row does not come back while a visible row holds its file.
- `other_spellings` reads every path once per call, however many it is asked about, because hundreds of files can come back together. It folds only a path whose last digits match, as no spelling changes a digit and default names differ in theirs. `find_returned` compares the files themselves without the lock.

### Changing files

- Every path that belongs to an item is listed in `companion_files`, which `extra_files` reads. Delete, Trash, cleanup, rename, duplicate and the choice of an export's name all use it, so a new sidecar must be added there and to the sibling list in `SaveDestination::reserve` (`media.rs`). The `<name>.assets/` folder is handled separately (`remove_assets`, `copy_assets`, `trashed_files`), because it is a folder.
- Delete, Trash and rename close the item's editor first, since an open editor would save to the old path. Trash and rename first let it [save](capture.md#saving-before-grab-it-ends) what is being typed, and a rename is refused when it cannot. Rename validates the name before closing it, so that a refused name does not cost the user their open editor.
- A recording is not renamed while a recording it is joined into is open in the video editor, because that window would save the old name again. The same goes for one that an undo step of an open window still names: `remember_sources` keeps every source its edits have named since it opened.
- A recording is not renamed, deleted, trashed or cleaned up while it is exported (`refuse_while_exporting`). Its editor would close, and nobody would see the export fail.
- The main file goes first. If it cannot be removed or renamed, nothing else changes; a sidecar that fails is only logged. When the row cannot be updated after a rename, the files are moved back.
- Names are refused if any supported system would refuse them (reserved characters, Windows device names, a leading or trailing dot), so that a save folder can move between systems. The 255-byte limit is checked against the longest sidecar name as well as the file's own (`names_fit`). A temporary file must therefore not have a longer name than the sidecar it becomes. A duplicate's name is cut until it fits.
- **Delete and Trash leave another app's files alone.** `<name>.assets/` goes only when every file in it has a name that `save_fresh` gives (a 13-digit time stamp) or belongs to the system, such as `.DS_Store`, and it has no subfolder. A capture's `<name>.meta.json` stays when it is JSON without `capturedAt`, which Grab-it always writes. Typora, for one, names its picture folders the same way.
- A name counts as taken when any sidecar or assets folder with that name exists, even without its media file. Otherwise the renamed item would take over someone else's edits. `same_file` still allows a change of case on a disk that ignores case.
- A GIF and an MP4 never get the same name, because their sidecars and thumbnail are named from the stem alone. Older versions allowed it. In such a pair the sidecars belong to the MP4 (`own_files`), whatever the capitals of its ending (`in_any_case`), and a rescan gives the GIF its own thumbnail, `<name>.gif.png`.
- A duplicate keeps the original's time, tags and notes, but not its star, text or description. When its edits cannot be copied there is no duplicate, because one without them would show what the user blurred. Any row at the copy's path when it is added goes (`add_copy`): the file is new, so a rescan or a focus found it half made and gave it a trashed capture's marks. A capture changed in another app is read again first, or the copy would keep its old picture and size for good.
- `export_shot` exports the original without its edits, writes beside the target and then renames, and refuses to write over the capture or its sidecars.
- On Windows, rows hold verbatim paths (`\\?\C:\…`), because `fs::canonicalize` returns them. Many apps refuse those, so a path that leaves Grab-it goes through `shared_path`, which drops the prefix unless the path is too long without it.
- **Open with…** uses the OpenURI portal on Linux and `SHOpenWithDialog` on Windows. macOS has no system chooser an app can show, so the entry is hidden there.

## Thumbnails

- Thumbnails are PNGs that fit in 400 px. Captures use `<save folder>/thumbs/` and recordings use `recordings/thumbs/`. Each has a matching `YYYY-MM` child for monthly files, so that files with the same name in different months do not share one.
- A thumbnail older than its new capture was left by another file of that name, and is made again.
- One made from the original is given the original's modified time. Edits put back from the Trash after their capture are older than the new thumbnail, and would not make it stale otherwise.
- They are written to a uniquely named temporary file and renamed, because a rescan and the window can make the same one at once.
- A thumbnail that cannot be written, as in a read-only save folder, does not keep a capture out of the Library. `thumbnail_bytes` then makes it in memory each time it is asked for.
- **An edited capture's thumbnail is never made from the original**, which would show what the user blurred. `is_edited` means that an annotations sidecar exists. With no thumbnail yet, the backend answers `NoThumbnail`.
- The window draws edited thumbnails itself (`loadThumbnail`, `renderCapture`) when `thumbStale` is set, then saves them with `library_save_thumbnail`. The saved file's modified time is set to when those edits were saved, not to the current time. Edits saved while it was being drawn therefore still leave it stale, and a drawing older than the sidecar is refused (`OutOfDate`). `shot_annotations` reads the sidecar's time before its contents for the same reason.
- A thumbnail drawn from edits ends with `DRAWN_MARK`, after the end of the PNG, where picture readers do not look. One without the current mark is stale, because an earlier version drew it and may have left something uncovered. Raise the number in the mark when a fix to `renderCapture` must reach thumbnails that are already saved.
- When drawing fails, the saved thumbnail is used if there is one.
- An MP4's thumbnail needs ffmpeg. It is made when first shown, and the command waits up to 30 seconds while ffmpeg is being checked or downloaded. A GIF's is its first frame.
- The frontend fetches a thumbnail as its tile nears the viewport, at most six at a time and newest request first, and caches blob URLs by id, path, size and `editedAt`. A failed fetch is not tried again until that key changes.

## The window

- A change to which captures there are, or to what was read from them, emits `library-changed`, and each window reloads what it shows. A star, tag or note changes one row, so the window updates that itself and tells the sidebar through `onShotChanged`.
- A reload asks for as many rows as are loaded, in several pages when needed, because the backend caps one at `MAX_PAGE` (500). Fewer rows would move the grid and close the details.
- A page belongs to the query object it was asked for (`shownQuery`). One that arrives after the search has changed is dropped.
- `followToday` checks every 30 seconds and on focus whether the day has changed. A date filter that matches a preset, such as Today, then moves on with it.
- Copy and Pin go through `finished.ts`, which renders saved edits, so that a blurred detail never leaks from the Library. Only actions that name the original or the file hand out the unedited image. An unreadable sidecar is an error, never a reason to use the original.
- Text searches keep their relevance order in one run. Without words the grid is grouped by local day.
- A tile takes focus on click because WebKit on macOS does not focus buttons, and the grid's arrow keys need a focused tile.
- `.tile-main` sets `align-items: stretch`. WebKit as of Safari 18.2 starts a flex button's children at their own width, which is nothing for a picture frame.
- A double-click opens the tile its first click landed on. That click opens the details, which can narrow the grid and move another tile under the pointer. The details can open under the pointer as well, so a second click that lands on them (`detail` above 1) presses nothing there and opens the tile.
- The grid is one `Tab` stop: only the tile last focused, or else the selected or first one, keeps its buttons in the `Tab` order, and the arrow keys move between tiles. Otherwise the details, which come after the grid, are hundreds of presses away. **More actions** in the details opens the tile menu, because Macs have no Menu key.
- When the capture in use goes, by a delete, the Trash or a change from outside, the focus moves to the next tile. React drops the focus of an element it removes without a `blur`, which is how the window knows that the capture was still in use.
- An error from reading the list is kept apart from one from an action. Each goes once its own kind works again, and neither stops the list from loading more.
- `NoteDrafts` keeps each note from the first key until it is saved, outside the details, so that it outlives them. It is saved when the field loses the focus, when the details close or show another capture, and before the window closes (`beforeClose`).
- Tag saves are queued one at a time and build on the latest saved tags, so that quick edits do not overwrite each other. Bulk actions run item by item, carry on past failures and report them as one error.
- The window works without any of its events or status commands: a failed listener leaves that part out.

## Search

- `shots_fts` is an FTS5 table over OCR text, tags, notes, app, window title, AI description and AI tags. Its `rowid` is the shot's id. Triggers on `shots`, `shot_tags` and `shot_ai_tags` rewrite a shot's row whenever an indexed column changes, so a new searchable column needs the table and all the triggers rebuilt in a migration, as migration 3 does.
- FTS5's `unicode61` makes one word of a whole Chinese, Japanese or Thai sentence. The triggers therefore pass each column through `split_for_search` (`unspaced.rs`), which puts a zero-width space beside every character of such a script, and `fts_query` does the same to what is typed, so `金額` is searched for as the phrase `金 額`. `parse_snippet` takes the zero-width spaces out again. `Library::add_functions` registers the function; a connection without it cannot write to `shots`.
- Left alone, `unicode61` also ends a word at a vowel sign, so a Thai or Hindi word matched others with the same consonants. The table therefore counts marks (`categories`, `Mn` and `Mc`) as parts of words. Text is composed first (NFC), so that Korean and Japanese taken apart, as macOS file names are, match what is typed. The selector that follows many emoji is a mark too, and gets its own break.
- `fts_query` quotes each word and matches it as a prefix. Every word must match, and FTS5 syntax typed by the user is searched for as text. Each word costs a walk over every capture it matches while the lock is held, so a pasted page would freeze the app for minutes. Only the first `MAX_WORDS` words that differ are used, each cut to `MAX_WORD_CHARS`, and a word that only begins another is left out because the longer one already requires it.
- Results with words are ordered by rank, others newest first. A result reports the first field that matched, in `FIELDS` order, which must stay the order of the index columns.
- Snippets mark matches with private-use characters (`HIT_START`, `HIT_END`), which cannot clash with real text.
- User tags and AI tags are in separate tables. Search, the tag filter and the sidebar treat them alike; cleanup does not.
- Tags are trimmed, cut to 64 characters and compared without case. SQLite's `NOCASE` folds only A to Z, so queries compare tags with `folded`, a function registered on the connection. It must stay out of the schema, where an older Grab-it could not run it.

## Cleanup

- Cleanup removes items older than their kind's Keep setting, by capture time, to the Trash or for good. It runs after the startup rescan and once a day. The thread checks hourly, so a computer that slept through the day still cleans up soon after.
- **Protected items are never removed** (`is_protected`): starred, tagged by the user, with notes, or with annotations or recording edits. AI tags do not protect an item. So is a recording that another one's edits use (`Joined` in `joins.rs`), and when those edits cannot be read from the disk. An item open in an editor, or a recording still being made, is left for the next run. So is one whose note is being typed: the page says so with `library_note_typing`, because a note reaches the database only when it is saved.
- **Cleanup removes only what Grab-it made** (`is_proven`), because the save folder may be one that other programs fill too. The proof is `shots.mode`, which a file without proof does not have:
  - a screenshot gets it from its `meta.json`;
  - a recording gets it when Grab-it saves it. A rescan gives it to an MP4 with a `.cursor.json`, which every MP4 recording has, or with a name only Grab-it gives: one from an earlier version, or an edited export. A GIF needs a name in Grab-it's form. An MP4 named only by its date and time proves nothing, as OBS uses the same name;
  - a rename, a move and a duplicate keep it. A new file that may belong to a starred row, but could not be matched, gets `unclear`, which counts as no proof.
- Old files left for lack of proof are counted in `LibraryStorage::unproven`. Settings and the Clean up dialogs show the count, so that recordings kept this way are no surprise.
- Each item is read and checked again just before removal, so starring or editing it during a run spares it.
- The Keep and removal settings are read again before each item as well (`KeepRules`), so a choice saved in Settings counts for everything a run has not reached yet.
- The Clean up dialog sends the count and size it showed as `confirmed`. When more is due by then, nothing is removed and the user is asked again.
- **Purge now** is the same command with zero days for the chosen kinds. Protected items stay.
- An item that cannot be removed stays and is counted in `Cleaned::failed`. The dialog and the Library's notice say so, and `CleanupLock` keeps the last run's count for the Storage popover, because an automatic run usually has no window to tell.
- One cleanup runs at a time. `CleanupLock` keeps `running` and `stop` under one lock, so that a Stop that arrives as a run ends cannot cut the next one short.

## Text recognition

Everything that reads text (the Library queue, Capture text, **Copy text**, Annotate with AI and Blur private details) goes through `Ocr::read_image`. It uses Vision on macOS and Windows.Media.Ocr on Windows, and falls back to [ocrs](https://github.com/robertknight/ocrs) when the system engine is unavailable or fails. Linux always uses ocrs. Nothing leaves the computer.

The engines and the code readers take no transparency, and dropping it turns most clear backgrounds black, which hides black text. `papers` therefore looks at the colours that border a clearer part: dark ones are read on white, light ones on black, and a picture with both is read twice. `read_picture` keeps a line of the second reading only where the first found none.

### The queue

- One thread (`grab-it-ocr`) reads waiting captures, newest first and one at a time. It waits while a capture overlay is open, so that it does not take the processor from the selection. After each capture it wakes the AI queue.
- **A capture whose file cannot be reached stays waiting**, as the save folder may be on a drive or share that comes back. `is_away` tells that from a broken file, which is marked failed. `Away` leaves such captures out of the queue, so that they hold up no others, and tries them again after 5 seconds, then half as often each time down to every 5 minutes. A file that is gone for good is hidden by the next rescan. The AI queue does the same.
- `TextOcr` holds the one engine. The queue and immediate reads (`read_now`) use it at the same time, so that Capture text never waits behind a long queue.
- **The engine is let go after a quiet minute** (`QUIET`), because it and its buffers keep hundreds of megabytes: five captures of a dense table left 613 MB in use for good, and 190 MB with this. `wait` times the minute from the last use, and `read_now` wakes the thread so that its own reads count. On Linux `release` also calls `malloc_trim`, or glibc keeps the freed memory. Loading the engine again takes 30 to 100 ms, so nothing loads it ahead of time; `GRAB_IT_TRACE_OVERLAY` prints it.
- **On Linux every thread shares two heaps** (`share_heaps_between_threads`). glibc otherwise gives each its own, and capture buffers freed on a dozen threads left 210 MB in the main process a quiet minute after a few captures, against 56 MB with two. Reading text and encoding are no slower. A fixed `M_MMAP_THRESHOLD` saves as much, but made reading text 12 to 15% slower and the frozen image 1.4 ms (4K: 5 ms) later.
- The ocrs models are loaded before either path reads anything, even where a system engine will do the work. If they cannot be loaded, OCR fails on every platform: the Library says so, and the next capture tries again.
- `store_text` stores the plain text before it decodes codes. Release builds abort on a panic, so a capture that crashes the decoder is by then marked as read and does not crash Grab-it again on every launch.
- Code values are then appended to the text, one per line, so that search and **Copy text** include them.
- **Copy text** on a capture that is waiting or failed reads it at once and stores the result.

### Stored word boxes

`ocr_words` holds the lines as JSON (`ocr::OcrLine`): `[{text, x, y, width, height, words: [{text, x, y, width, height}]}]`. Boxes are axis-aligned, in the pixels of the original PNG and clipped to it. It is `NULL` for recordings, for captures not read and for captures read before migration 6, which are not read again. Codes have no boxes. Search uses `ocr_text` only.

`lines_text` builds the plain text from the boxes: it rejoins split fragments of one baseline, keeps spaced toolbar labels apart, adds a blank line at paragraph gaps and column changes, and restores indentation. An offset is indentation (`is_indented`) in code, and in any other block whose left edges step in by at most eight characters at a time, unless its lines are centred or right-aligned (`is_aligned`). So a centred dialog, a centred heading or a chat reply on the right is not pasted with spaces in front, but shell, SQL and nested lists keep theirs. Outlines such as YAML and bullets may step in further. Lines without a box are joined with newlines.

### Vision (macOS)

- Grab-it sets no macOS minimum version. `read` looks `VNRecognizeTextRequest` up at runtime and gives `None` before macOS 10.15. The list of supported languages is available from macOS 12; earlier versions use Vision's default.
- Vision's boxes are normalised with the origin at the bottom left. `pixel_rect` converts them, and word ranges are counted in UTF-16 units (`word_ranges`).
- Images of at most 2048 × 2048 px are upscaled 2× first, because Vision drops or mangles 11–13 px UI text and dark monospace lines. The filter is bilinear, as bicubic leaves halos on thin light-on-dark strokes.
- Text that looks like code (`is_code_like`) is read again without language correction, so that operators and identifiers keep their spelling. That read is kept only when it has at least as many lines. Without correction Vision can put Cyrillic lookalikes inside Latin words, which `normalise_mixed_script_homoglyphs` fixes.
- Vision also reads short words and names such as `x`, `if` or `c` wholly as Cyrillic. Nothing in the word gives that away, so `replace_stray_cyrillic` looks at the whole capture: one Cyrillic letter without a Latin twin anywhere means the Cyrillic is real, and nothing more is changed. Otherwise every lookalike in code becomes Latin. In other text only words with a Latin letter and single letters do, as `СМС` beside `OK` can be real.
- Icons are often read as letters. Single characters are dropped, two-character lines need a confidence of 0.5, and `strip_leading_icons` removes an icon from the front of a short label. Vision's text and boxes cannot tell the `J` of `J Smith` or a bullet from an icon, so `starts_with_text` measures the pixels first: a character keeps the size it has in the label's own font (`is_drawn_like`), while an icon is taller or wider. A tick looks the same either way and is removed. Lone `}`, `{`, `)`, `]` and `;` are kept when they line up with nearby text (`filter_structural_lines`), because code needs them.

### Windows

- `TryCreateFromUserProfileLanguages` gives no engine when none of the user's languages has OCR installed; ocrs reads the image then.
- The engine reports no confidence, so only single-character lines are dropped, as with ocrs.
- Its own line text has a space between every word, and it returns each Chinese or Japanese character as a word. `line_text` joins the words itself: `unspaced::runs_on` says which take no space, and a gap as wide as the line is high keeps one.

### ocrs

- ocrs boxes a word so tightly that the edge of a wide character, such as the `@` of a monospace font, is cut off and read as `?`, `0` or `G`. `read_tile` widens each box by `WORD_MARGIN` before it is read.
- The bundled model knows ASCII only and puts `?` for any other letter. When no system engine is available, `misses_letters` looks for a `?` in front of a letter, and the card then says so. A `?` at the end of a word cannot be told from a question, so a lone `caf?` gets no hint.

### Large images

- Every engine shrinks a large image until ordinary text is unreadable, or refuses it, so `ocr_tiles.rs` cuts it into tiles:

  | Engine | Tiles |
  | --- | --- |
  | Vision | At most 1792 px a side and never taller than wide, since it shrinks a tall picture more. An image that is upscaled first is read in strips of its full width, at most 712 px high. |
  | Windows | `OcrEngine::MaxImageDimension` a side |
  | ocrs | Full width, and three quarters as high (at least 1200 px). It squeezes each picture to 800 × 600, so text in a wide, flat tile would be lost. |

- Neighbours share at least 128 px of height and 512 px of width, so that a row, or a word as long as an email address, is whole in one of them. Tiles shrink evenly to fit, so none is a narrow leftover.
- Each tile owns a core that ends halfway through the overlap, and offers lines whose middle is at the height of its core or up to 32 px past it. Tiles measure the same line a pixel or two apart, so without that slack a line on a seam could fall outside both cores.
- `merge_tiles` joins what neighbours read of one row into one line. Of a word read twice it keeps the one that is whole, and a word cut in both tiles is put together from the letters they share. What is left over and covered by at least half by another tile's line is dropped.
- `reading_order` then sorts the merged lines. Vision's version, which ocrs uses too, reads side-by-side columns one after the other; the Windows version sorts by rows only.
- A scrolling capture can hold thousands of lines, so each step has to grow about in step with them. `split_around_multiline_columns` tries every row as the start of a block of columns, but adds the rows below one at a time to the columns found so far, and stops once one column spans everything that is left.
- The tile and filter logic is also compiled for tests on every platform, so it can be changed and tested on Linux. Only the engine calls need the real system.

### Models

- The ocrs models (about 12 MB, CC BY-SA 4.0) are listed under `bundle.resources` in `tauri.conf.json`, so packages, `tauri dev` and tests all find them without a network.
- To update them, replace both files and change the checksums in `ocr::tests::MODEL_SHA256` and `ocr-models/LICENSE.md`.
- `GRAB_IT_OCR_MODELS` loads them from another directory.
- `remove_downloaded_models` deletes the copy that earlier versions downloaded into the app data directory. It removes only its own files, and the folder only when it is empty.

## Codes

- `codes::decode` tries `VNDetectBarcodesRequest` first on macOS and uses [rxing](https://github.com/rxing-core/rxing) when Vision is missing, fails or finds nothing. The fallback is what keeps MaxiCode and light-on-dark codes working there. Windows and Linux use rxing directly.
- Vision's symbologies are matched by name, because linking the constants would fail on macOS versions that lack the newer ones.
- rxing finds 1D barcodes in ordinary prose. `validate_1d_result` therefore decodes 3 px bands beside each 1D hit and requires three neighbouring bands to agree on format and value. The points rxing reports are no guide to how wide the bars are: for Code 39 and Telepen the second one is wrong, and for GS1 DataBar both lie inside the code. Only the first is always on the bars, so `bar_extent` walks from there to the quiet zone on each side. 2D codes have error correction and skip this.
- rxing looks for more codes only beside one it has found, a few levels deep, so it leaves most of a large sheet unread. `decode_with_rxing` paints over the codes it has found and looks again until nothing new turns up. A picture with one code is still read once. What is painted must cover the code without touching the next one: for QR codes rxing reports sometimes the outer corners and sometimes the middles of the finder squares, so `finder_margin` measures the dark square around the first point, and for barcodes `bars_area` follows the bars up and down.
- rxing's MaxiCode reader panics on a picture under 33 px high or wide, which is too small to hold one. `SMALL_FORMATS` leaves that format out there.
- rxing is built without its default features to keep its `image` dependency, SVG reading and result parsers out of the binary. `encoders` is a dev-dependency feature, used to draw codes in tests.
- **Capture text** decodes codes before it reads text. When it finds any, it copies their values, one per line, and the card offers the surrounding text separately. That text is not tidied by AI, and an OCR failure only leaves it out.
- **A decoded link is never opened by itself.** Only `http://` and `https://` values count as links, since a code can hold any scheme, and only the card's **Open link** opens one.
