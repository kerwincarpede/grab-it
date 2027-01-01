# Saved data standards

Grab-it updates itself, so every release opens files that older releases wrote, and an older release may meet newer files. A change that cannot read yesterday's data loses someone's captures.

Where the files live: [capture](../architecture/capture.md#files-on-disk), [recording](../architecture/recording.md), [settings](../architecture/settings.md) and [library](../architecture/library.md).

## Originals

A capture in `originals/` and a recording in `recordings/` are never modified. Edits live beside them and are applied only on copy or export.

## `settings.json`

- Every new field has `#[serde(default)]`, or `skip_serializing_if` when optional, so that older files load.
- To rename a value or field, keep the old name loading with `#[serde(alias = "...")]`. `webcamShape: "rounded"` still loads as `squircle`.
- Secrets go in the system keychain (`keychain.rs`), never in this file.
- Settings the operating system keeps, such as starting at sign-in, stay with it.

## Library database

- Migrations are in `library::MIGRATIONS`, tracked by `PRAGMA user_version`. **Append new ones. Never edit, reorder or remove old ones.**
- A new column is nullable or has a default. Treat `NULL` as "not known yet", because older rows have it.
- Add a test that migrates from the previous schema version, like those in `library.rs`.

## Sidecars

- `<name>.meta.json`, `<name>.annotations.json`, `<name>.edits.json` and `<name>.transcript.json` are formats that later versions must keep reading.
- **A version this build does not know is an error, and the file is never overwritten.** Keep it that way.
- Adding an optional field needs no new version. Changing what a field means does.
- Within a known version, readers skip annotation shapes, zooms and tracks they do not recognise. Rust's `validate_edits` is stricter about clips and cues: one malformed entry refuses the whole file, so new kinds of clip or cue need a new version.
- Write the lowest version that can hold the content, so that older builds open what they can. `versionForEdits` does this for `edits.json`; the versions are listed in [video editor](../architecture/video-editor.md#edits-sidecar).
- The edits of a picture that is not a PNG, which only `--open editor` can open, are in `<name>.<ending>.annotations.json`, so that `IMG_1.jpg` and `IMG_1.png` do not share them. Older versions wrote `<name>.annotations.json` for both. A PNG still uses that name, and `write_annotations` marks the file with `"format": "png"`. Without the mark it may belong to either picture, so both find it, and the first save for the PNG leaves a copy for the others (`keep_for_namesakes`).
- A new kind of sidecar must be added to `library::extra_files` and `SaveDestination::reserve`, so that it is moved, renamed and deleted with its capture and never adopted by another.

### Transcripts

`<name>.transcript.json` is written by **Transcribe** in the video editor. Times are in the recording. Editing captions never changes it; only transcribing again does.

```json
{
  "version": 1,
  "model": "whisper-base",
  "language": "en",
  "segments": [
    { "startMs": 0, "endMs": 2400, "text": "Click Save.", "words": [{ "text": "Click", "startMs": 0, "endMs": 600 }, { "text": "Save.", "startMs": 650, "endMs": 1300 }] }
  ]
}
```
