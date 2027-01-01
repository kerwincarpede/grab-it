# Video editor

The window that plays an MP4 recording, edits it on a timeline (trims, clips, tracks, zooms, captions, a backdrop) and exports the result as a new MP4 or GIF beside it. The recording itself is never written. GIFs have no editor.

Related docs: [recording](recording.md) for how the MP4 and its pointer and sound sidecars are made, [image editor](image-editor.md) for the backdrop, [releases](../releases.md) for where ffmpeg comes from, and [saved data](../standards/saved-data.md) for the compatibility rules every sidecar follows.

## Files

Rust files are in `src/grab-it/src-tauri/src/`, frontend files in `src/grab-it/src/recording/`.

| Path | What it owns |
| --- | --- |
| `joins.rs` | Which recordings an edits sidecar uses, and renaming them in it |
| `recording_editor.rs` | Which recording each window shows, the `grab-it-video` scheme, the edits sidecar, sound sources, export, subtitle files |
| `recording_player.rs` | The page's address, letting it play recordings from disk on Linux, and what to say when it cannot be played |
| `export_frames.rs` | The threads that read, draw and write an export's frames |
| `zoom.rs` | The zoomed view at a moment, pointer smoothing, drawing a view for export |
| `recording_suggest.rs` | Pauses in a recording's sound, and short auditions |
| `waveform.rs` | Peaks for the waveform lanes, and the cache they share with the filmstrips (`MediaCache`) |
| `filmstrip.rs` | The small pictures shown along each clip, and one frame for a backdrop the player cannot supply |
| `recording_picker.rs` | The Library's recordings that can join the open one |
| `editor_size.rs` | The size the editor window opens at |
| `transcribe.rs` | The Whisper model, transcription and the transcript sidecar |
| `ffmpeg.rs` | Running and probing ffmpeg, the H.264 encoder (`Video`), the shared sound filters |
| `RecordingEditor.tsx` | All editor state, the undo history, playback and export |
| `api.ts` | Calls to Rust and the export plan's types |
| `edits.ts` | Reading and writing the edits sidecar |
| `clips.ts` | The sequence of clips and gaps, and conversion between sequence and recording time |
| `tracks.ts` | Tracks, links, ripple edits, snapping and the flattened picture |
| `zooms.ts`, `captions.ts`, `suggestions.ts`, `waveform.ts`, `timelineZoom.ts`, `layout.ts`, `volume.ts`, `film.ts`, `ruler.ts`, `clipDrag.ts`, `openOrder.ts`, `soundStep.ts`, `keys.ts` | The logic of each feature, without React |
| `Timeline.tsx` | The scroller, the ruler, the playhead and the timeline's zoom |
| `TimelineRow.tsx`, `TrackRows.tsx`, `TrackRow.tsx`, `TrackHead.tsx`, `ClipTrack.tsx`, `TrimStrip.tsx`, `ZoomTrack.tsx`, `CaptionTrack.tsx`, `WaveformLanes.tsx` | The rows the timeline scrolls, each a name on the left and a lane |
| `SidePanel.tsx`, `SuggestEditsPanel.tsx`, `RecordingPicker.tsx` | The panels docked beside the preview |
| `RecordingVideo.tsx`, `TrackAudio.tsx` | The preview's video players and its separate sound |
| `RecordingVideo.tsx`, `openOrder.ts`, `seeker.ts`, `PreviewNotice.tsx` | The players, the order they open in, seeking them, and the notices over the preview |
| `ExportButton.tsx`, `exportChoices.ts`, `exportProgress.ts` | The Export button and its menu, the sizes it offers, and the progress and time left |

## Windows and file access

- `windows::show_recording_editor` opens one window per recording (`recording-<n>`, route `#/recording`) and focuses the existing one if the recording is already open. `RecordingEditorState::register` must run before the webview is built, because the page asks for its recording as soon as it loads.
- Registration keeps the canonical recordings root the window opened with. Every later request resolves against that root, so the editor keeps working for a recording from an earlier save folder, or after the setting changes.
- `allowed_video` is the security boundary for the scheme and every command that takes a recording. It canonicalises both paths and accepts only an MP4 directly in the root or in a direct `YYYY-MM` folder. Do not open a path from the page without it.
- A **source** names a recording within the root: `name.mp4`, or `YYYY-MM/name.mp4` with a forward slash on every platform.
- `recording_export`, `recording_audition`, `recording_waveform`, `recording_filmstrip` and `recording_frame` carry raw bytes, so they are byte commands typed by hand in `api.ts`. The rest are in the generated bindings.
- `recording_choices` lists only recordings that `allowed_video` accepts for that window, so everything in the picker can be joined.
- The window opens at the size and maximised state it was last closed with (`video-editor-window.json` in the app data folder), held to the screen's work area. An unreadable file gives the first size.
- The window opens dark twice over: `show_recording_editor` sets its background colour for the time before the page, and `index.html` sets the page's before its styles load. Without the second the page paints white first.
- `app/Tips.tsx` draws the editor's tooltips from ordinary `title` attributes, because the browser's own cannot be kept inside the window or off an open menu. While the pointer is on an element, its title and its ancestors' are taken off so that the browser shows nothing, and are put back when it leaves. Write a title as a short name, with `tip()` adding the key. A title that only repeats the text already on the control is not shown, unless that text is cut short or hidden.

### Playing the recording

- The page plays from `grab-it-video://localhost/<encoded path>` (`http://grab-it-video.localhost/…` on Windows). `serve_video` caps open-ended ranges, and requests without a range, at 4 MB (`MAX_CHUNK`), so a long recording is never read into memory whole.
- WebKitGTK's player does not load an app's own scheme, so on Linux `videoSrc` gives the page a `file://` URL and GStreamer reads the recording straight from disk. Nothing is copied and nothing listens on the network.
  - WebKit shows `file://` media only to a page of a local scheme. So on Linux this window loads the app's page from a scheme of its own, `grab-it-player` (`recording_player::page_url`, `serve_page`), and `recording_player::plays_files` marks that scheme as local. It also turns on `allow-file-access-from-file-urls`, without which a local page is no longer the same origin as itself, for `recording-*` windows only.
  - Never mark the app's own `tauri` scheme as local. WebKitGTK keeps one list of local schemes for the whole app, whichever web context it is set through, and hands it to every page opened later. Without the setting above those pages are refused their own `blob:` URLs, so the overlay, the image editor, pins and thumbnails lose their pictures until the app restarts. `e2e/specs/recording.ts` guards this. `npm run tauri dev` still does it, because its pages all come from `http`.
  - The other windows are not of a local scheme, so they are refused any `file://` URL. Scripts cannot read a file this way in the video editor either: `fetch` and `XMLHttpRequest` are refused, and so is reading back a canvas that holds an image from a `file://` URL. A canvas that holds a video frame can be read back, and exporting the Blurred capture backdrop relies on that.
  - The page only ever has paths that Rust has already checked (`recording_info`, `recording_source`, `recording_pick_source`). Never build one from anything else.
  - Do not go back to `blob:` URLs. WebKitGTK 2.52 plays a blob through GStreamer's `queue2` with a 2 MB ring buffer. The buffer overwrites bytes that the demuxer has yet to read whenever it has once read further ahead, so most recordings over 2 MB fail to open or play damaged.
- On macOS `lib.rs` replies on the main thread. WebKit raises an exception that quits the app when a reply made on another thread reaches a request the player has cancelled, which it often does on play and seek.
- The preview keeps one `RecordingVideo` for each recording and leaves it mounted, paused and hidden while another is on show. WebKitGTK does not reliably show a recording again in a new element or from a new URL. For the same reason the players are rendered in sorted order, because moving a playing element in the DOM can reset its pipeline.
- A waiting player is transparent (`opacity: 0`), never `visibility: hidden` or `display: none`. WebKitGTK parks a player that is muted and out of sight, and does not wake it if it is unmuted before it is shown again, so the recording would come back black and never play. A waiting player rests on the first frame of its next clip (`nextStart`), so a join shows no stale frame.
- The play loop reads the clip under the playhead from `playRef`, which a layout effect keeps in step with the page. In an ordinary effect a frame can run between the switch of players and the update, pair the old clip with the new player, and throw the playhead back.
- GStreamer can say a recording can play (`canplay`) while its size is still 0×0, and send the size a few milliseconds later in a `resize` event. `RecordingVideo` waits `SIZE_WAIT_MS` for the size before it calls the recording unplayable, and a size that comes later still takes the notice away.
- The players open one at a time, the one on show first and the separate sound last (`openOrder.ts`). Several GStreamer pipelines starting together can deadlock WebKitGTK's page.
- On Linux the player also needs GStreamer's H.264 parser and its H.264 and AAC decoders, which some distributions do not install. The packages recommend them ([releases](../releases.md#linux-packages)). When a recording cannot be played, or plays without a picture, `recording_probe` asks ffmpeg for its length and size. If ffmpeg can read it, editing and Export go on without a preview, and the notice gives the command that installs the decoders (`player_packages`). The Blurred capture backdrop then has no player to take its frame from, so `exportSources` gets it from ffmpeg (`recording_frame`), as it does while a player has yet to show a frame. An export whose frame cannot be read stops and says so. If not, the recording counts as missing.

## Edits sidecar

`<name>.edits.json` holds every edit and is written as each change is committed. `recording_info` refuses a version it does not know, so the recording does not open and the sidecar is not overwritten. If Rust accepts the file but `parseEdits` cannot, the page opens read-only.

A sidecar that uses everything looks like this:

```json
{
  "version": 7,
  "tracks": [
    { "id": "video-1", "name": "Video 1", "kind": "video", "clips": [
      { "id": "own", "source": "2026-03/2026-03-07 09-05-01.mp4", "startMs": 1250, "endMs": 9500, "link": "l1" },
      { "id": "g1", "gapMs": 1500 },
      { "id": "c2", "source": "2026-04/2026-04-08 14-20-11.mp4", "startMs": 0, "endMs": 4000 }
    ] },
    { "id": "audio-1", "name": "Audio 1", "kind": "audio", "locked": true, "clips": [
      { "id": "s1", "source": "2026-03/2026-03-07 09-05-01.mp4", "startMs": 1250, "endMs": 9500, "atMs": 0, "link": "l1", "volume": 60 }
    ] }
  ],
  "backdrop": { "fill": "ocean", "padding": 64, "radius": 36, "radiusUnit": "pt", "shadow": true, "aspect": "9:16" },
  "zooms": [
    { "id": "z1", "startMs": 2000, "endMs": 4500, "scale": 2, "focus": { "kind": "area", "x": 0.25, "y": 0.4 } },
    { "id": "z2", "source": "2026-04/2026-04-08 14-20-11.mp4", "startMs": 500, "endMs": 2500, "scale": 1.5, "focus": { "kind": "cursor" } }
  ],
  "removeNoise": true,
  "captions": {
    "burnIn": true,
    "style": { "look": "outline", "size": "large", "position": "top" },
    "cues": [{ "id": "q1", "startMs": 1300, "endMs": 2600, "text": "Click Save.", "spoken": { "text": "Click Save.", "startMs": 1300, "endMs": 2600 } }]
  }
}
```

Exactly one of these holds the sequence:

- **`trim`** `{startMs, endMs}`: one clip of the sidecar's own recording. It is absent when the whole recording is kept.
- **`clips`**: several clips and gaps, in the shape Video 1's clips have above but without `link`.
- **`tracks`**: every track, top first. Video 1 (`video-1`) holds the sequence in order. Other tracks place each clip at `atMs` in sequence time, never overlapping on one track.

The remaining fields:

- `backdrop` is the image editor's. Its `aspect` is the export's shape.
- `zooms` and `captions.cues` are in their recording's time, not the sequence's, so they move with their clip. `source` is absent for the sidecar's own recording. One that lies outside every clip stays saved but hidden.
- `removeNoise` is absent until the user changes it. The export then follows how the opened recording was made.
- `spoken` on a cue is what the transcript said and when, whatever the cue's text and times have become since. A cue typed by hand has none.
- `captions.style` is absent for the default look (Box, Medium, Bottom).
- `volume`, a whole number from 0 to 99, and `muted: true` can be on an audio track and on its clips. Both are absent at full volume. Muting keeps the volume, so unmuting restores it.

Rules for changing it:

- `versionForEdits` writes the lowest version that can hold the edits, so older builds keep reading the sidecars they can. `trim` alone needs 1, `clips` 2, a gap 3, a `YYYY-MM/` source on a clip or zoom 4, cues 5 (`CAPTIONS_VERSION`), `tracks` 6 (`TRACKS_VERSION`) and a volume or a mute 7 (`VOLUME_VERSION`). A volume needs its own version because an older build would ignore it and export the sound at full level. The constants are in both `edits.ts` and `recording_editor.rs`; change them together.
- `withTimeline` writes `tracks` only when the timeline differs from the one its sequence would load as (`needsTracks`): an extra track, a clip that is unlinked or out of line, a volume or a mute, a lock or a rename.
- The page drops zooms, tracks and clips it does not understand. `validate_edits` in Rust checks only that `tracks` and `zooms` are lists, but refuses the whole file for a malformed entry in `clips` or `captions.cues`.
- Clips, zooms and cues name files. Renaming a recording rewrites every `source` that names it, in its own sidecar and in those of the recordings it is joined into (`joins.rs`). A duplicate's sidecar names the duplicate. A sidecar whose version is unknown is left as it is.

## Timeline model

- Sequence time starts each clip at the sum of the earlier clips' kept lengths. Convert with `toSource` and `toSequence`, address media by source and milliseconds, and address clips by id.
- The timeline has two time bases. One clip of the opened recording, with no other video track in use, shows the recording's own time with trim handles (`isJoined` is false). Anything else shows sequence time. `positionIn`, `timelineMs` and `spanOf` in `RecordingEditor.tsx` handle both.
- In memory a gap is a `Clip` with `gap: true`, an empty `source`, and its length in `endMs`. Neighbouring gaps merge, and the merged gap keeps the first one's id (`movedIndex` allows for this).
- A sequence always keeps at least one clip that plays a recording, and trims and splits leave at least 500 ms (`MIN_CLIP_MS`), or all of a shorter recording.
- The opened recording sets the output size, the video box and the frame rate, whatever the order of clips. Other recordings are fitted inside that box with black bars (`fitInside`).
- Until the opened recording's length is known, a sidecar without `clips` or `tracks` has no real sequence: its one clip is 0 to 0. `commitTracks` refuses to save that (`timelineKnown`), or it would replace the saved trim.
- Every edit is one undo entry and one save, made through `commitEdits`. Drags work on drafts and commit when the pointer is let go.
- `commitEdits` takes a change to the latest edits, which `historyRef` holds, never a whole set of edits from a render. Two commits in one render would otherwise undo each other. While an export runs it refuses every change with a notice, because the change would not be in the file, except captions that finish transcribing, which would be lost.
- Work that ends later, such as adding a recording, must not build on the render it started in. `addRecording` waits until no pointer and no key on a slider is held (`useReleased`), so it cannot land in the middle of a drag or a held arrow key, then saves the open drafts (`settleDrafts`), drops the rest (`dropDrafts`) and reads `latestRef`. A window that loses focus ends the wait for a key, whose release it will not hear, but not for a pointer: the drag is still open, and its release still arrives. A drag keeps the change it makes rather than a finished list, and applies it to the latest clips or zooms when it ends. It closes the panel only if it is still **Recording**.
- Undo and redo keep the playhead on the same moment of the same recording (`keepPlace`), or at the same time when no clip plays that moment any more. A split gives clips new ids, so the clip's id alone is not enough.
- Closing the window blurs the focused field and settles the Backdrop panel, which commits their drafts, then waits for the save. If that failed, closing tries it once more, and a second failure keeps the window open with a notice. Closing again with the same edits discards them, so a lost drive cannot hold the window open for good. A page that listens for the close must destroy its own window, which is why `capabilities/editor.json` covers `recording-*`.

### Tracks and links

- In memory the sequence is `RecordingEdits.clips`, and Video 1's entry in `tracks` holds no clips. Video 1 and Audio 1 always exist.
- A recording's sound is a clip on an audio track, linked to its picture. A sidecar without `tracks` loads with one such clip on Audio 1 for each clip that has sound (`defaultTimeline`).
- Clips that share a `link` move, trim, split, duplicate and delete together. Edits made with the sequence helpers in `clips.ts` must go through `reconcile`, which makes linked sound follow its picture and returns null if that would overlap another clip. It gives a clip it has not seen before sound of its own, as a newly added recording needs, except the one named as a copy (`copyId`): a copy has only the sound that is linked to its original.
- `linkClips` lines a group up with its Video 1 clip, or with its earliest clip when none is on Video 1. A clip linked to Video 1 cannot be dragged along its own track until it is unlinked (`moveInTime`).
- `cutSpan` removes a stretch from every track and closes the space. Ripple delete and Suggest edits both use it. It refuses to cut into a clip that is not linked to the picture being removed, or to change a locked track. Where `cutSpan` refuses for an unlinked clip, `rippleDelete` falls back to `liftOut`: only the clip and its links go, an unlinked clip that starts before the end of the stretch stays whole where it is, and what starts later moves up. It refuses only when two clips would then overlap. `proposeCuts` also keeps half a second between two cuts in one clip, and of two that are closer proposes the longer. Suggest edits has no such fallback, because its cuts must stay in time with the sound.
- Moving the trim start of a lone recording shifts its unlinked sound the other way (`shiftUnlinked`), so the sound stays at the same moment of the recording. `trimLone` checks for overlaps only after that shift, because linked sound that grows takes the place the unlinked sound moves out of. What that hides stays in the sidecar, so moving the trim start back restores it: `hiddenMs` on a clip is how much of its start is hidden, and `hidden` on a track holds the clips that are hidden whole, at a negative `atMs`. A cut that takes the start of the sequence moves `hidden` by as much of the recording as it took (`hiddenAfterCut`). Older builds ignore both.
- A lock also protects a track from edits made through links: if one clip in a group is locked or too short to split, the whole group is left alone.
- A moved clip must start at least 100 ms before the end of the output (`END_MARGIN_MS`), so it stays in sight.

### The picture

- At each moment the highest video track with a clip there shows, filling the box. Where there is none, the picture is a gap. `flattenPicture` turns the video tracks into one sequence ending with the last video clip, and both the preview and the export use it.
- Flattening can produce pieces shorter than any edit allows, down to less than a frame.
- A zoom shows only on the first piece that holds it (`zoomOwners`), eased within that piece (`zoomsWithin`) in both the preview and the export, so an edit that would move it to an earlier piece, or over the hidden part of another zoom, is refused. A cue shows in every Video 1 clip that plays its time.

## Preview playback

- The preview plays the MP4 as recorded. **Remove background noise** changes only the export.
- A `requestAnimationFrame` loop moves the playhead. It redraws the editor at most once in 12 ms (`TICK_MS`), because a fast screen, or WebKitGTK without vertical sync, calls it several hundred times a second. Cuts and ends are still checked on every call. At a cut it seeks the next clip's player and carries on. Over a gap the players pause and the playhead runs on `performance.now`.
- Every seek goes through `Seeker`. It keeps one seek running and remembers only the latest place asked for, because seeks that overlap while the playhead is dragged may leave WebKitGTK showing another moment. `timeOf` gives that place until the player arrives, so the playhead does not jump back. A paused player that stops more than 0.1 s short is asked again, at most twice, and a seek still running after a second no longer holds up the next.
- `pendingRef` holds a seek for a recording that has not loaded, including whether to play afterwards. Pausing must clear its `play` flag, or playback starts by itself once the file loads. `throughGapRef` and `handingOn` stop the `pause` events caused by a gap or a cut from being read as the user pausing.
- When the sound differs from the default arrangement (`needsTracks`), the videos are muted and `TrackAudio` plays each audio clip in its own element. `soundStep.ts` corrects its drift. Past 30 ms it plays 3% faster or slower until the sound is within 10 ms, changing the rate at most four times a second. Past 0.15 s it seeks, then leaves the seek a second to take hold unless the playhead jumped. Rate changes and seeks cost WebKitGTK a lot of CPU, and sound that cannot be decoded never catches up: correcting that on every frame took more than half a core.
- A clip's level is its own volume times its track's (`gainOf`), linear and at most 1. The preview sets it on the clip's `<audio>` element and the export passes it to ffmpeg as `gain`, so both sound the same. Louder than recorded is not offered, because an `<audio>` element cannot play it.
- `TrackAudio` opens a clip's sound five seconds before the playhead reaches it, then keeps it. A long sequence would otherwise start a player for every clip as the editor opens.

## Timeline rows

- Every row is a `TimelineRow`: a head `HEAD_WIDTH` wide that stays on the left, and a lane inset by `SIDE_PAD` on both sides. The scroller moves both ways, with the ruler held at the top. Nothing else may set a lane's inset, or its times stop lining up with the ruler's.
- The editor renders on every frame while playing. The rows are therefore memoised, take their handlers from `rows` in `RecordingEditor.tsx` (`useStable` gives each one identity), and never receive the playhead. Only the playhead's own elements move, by `transform`. Pass a row a new object or function each render and it draws on every frame again.
- Video 1 shows a `TrimStrip` for one clip of the opened recording and a `ClipTrack` for anything else.
- `recording_filmstrip` returns a tile count and one JPEG strip: a tile for every 3 s, at most 24, each taken from the keyframe before its moment. The filter resets that frame's time (`setpts`), because ffmpeg otherwise drops a frame from before the seek point. The probe gives the size the video is shown at, so a phone video held upright keeps its shape. Strips are made one at a time and cached in `filmstrips/` like the waveforms. `filmTiles` draws only the tiles in view.
- The ruler counts from the start of the kept part, as the time beside the play button does.
- A dragged track clip is drawn over the track under the pointer (`laneAt`). `moveInTime` decides whether it could land there, and decides again when it is let go.

## Panels and keys

- One panel is open at a time, docked beside the preview so that it never covers it. It closes from its button, its cross or `Esc`, not from a click elsewhere, so the timeline can be used with it open. The Backdrop panel commits its draft on any press outside it.
- A refusal is shown over the preview as an alert for five seconds, or until the next edit. The status bar is for state, such as whether the edits are saved.
- `Space` plays and pauses wherever the last click was. `takesSpace` in `keys.ts` gives it to a button or a checkbox only when the keyboard reached it, which is so after `Tab` until the next press of the pointer. Text fields and open menus always have it, and sliders never do. The rule sits in the window's one key listener, so a new button needs nothing of its own.
- `Esc` closes the open panel first, and otherwise clears every selection and takes the focus off a clip, zoom or caption, so that the arrow keys and `Delete` no longer reach it.
- Focus and selection are two things. `Tab` moves only the focus, because the controls for the selection come before the timeline and must still act on it when the focus passes other clips on the way. `Enter` selects what has the focus. A key that changes a clip (`editsClip`), or moves a zoom or caption, selects the focused one first, so it never changes another. The window's listener ignores a key the zoom or caption row has handled.
- The arrow keys, `Home` and `End` move the playhead only when no control, clip, zoom or caption has them. `frameStep` counts in frames, so steps forward and back land on the same ones.

## Timeline zoom

- The zoom is kept as pixels a second (`TimelineScale`; null fits the timeline), not as a multiple of fit. A drag that changes the timeline's length then leaves everything under the pointer in place. Only a zoom the user chooses is anchored, to the pointer or the playhead.
- While a pointer is held, `.timeline-hold` keeps the scroller at its width from the press, and following the playhead waits. Otherwise the browser would pull the scroll offset back from under the pointer.
- A press on the timeline first takes the focus from whatever has it. The rows prevent the browser's own focus change, so without this a caption field would be removed before its blur saves it, and the last button clicked would keep `Space`.
- The wheel listener is not passive, because it must stop the page from zooming. It takes one step per 100 px, so a trackpad's stream of small deltas does not run to the limit.
- Rows measure their own box to find a time, so they work at any zoom. Anything inside `.timeline-scroll` that must stay on screen needs `position: sticky` with a `left` that clears the row heads: `HEAD_WIDTH`, plus `SIDE_PAD` inside a lane. `var(--timeline-view)` is the visible track's width.
- Rows that draw only what is visible use the `track` range from `onViewChange`, which allows for the side padding. Labels use it too: `hiddenEnds` in `film.ts` gives how far a clip, zoom or caption reaches past each end of the view, and the label is moved in by that much.
- The preview gets at least 47% of the window's height, or less where that would leave under 400 px for the bars and the timeline, but never under 40%. The timeline scrolls when its rows need more.

## Zooms

- The row shows only the part of a zoom inside its clip. `commitZooms` applies how far that part moved to the whole saved zoom, as `commitCueSpan` does for a caption, so the part a cut hides is never lost.
- A new zoom starts as an area around the pointer at that moment, or the middle of the frame without a pointer track.
- `viewAt` in `zooms.ts` and `zoom::view_at` must give the same result, or the export stops matching the preview. That covers the 0.3 s ease (half the zoom each when it is shorter than 0.6 s), the smoothstep, growth as `scale ^ strength`, and holding the view inside the frame. Zooms on one recording never overlap.
- **Follow cursor** needs `<name>.cursor.json`. Rust smooths the path once (`CursorPath::load`) and gives the page the same points, rounded, that the export uses. The filter runs forward and then backward with a 0.25 s time constant, so the view neither lags nor leads.
- The export decodes frames as large as the deepest zoom needs, up to the recording's own size (`ExportClip::decode_size`). `draw_view` averages up to 4×4 samples a pixel when it shrinks a frame, so fine text does not shimmer.

## Sound sources

`audio_sources` lists where each source of a recording's sound can be read. Waveforms, transcription and Suggest edits build on it; the export uses `kept_sound`, which comes from the same list.

| What the recording has | Sources |
| --- | --- |
| `audio` in `<name>.cursor.json`, and the sound sidecar `<name>.sound.m4a` | One for each entry, at the same stream number in the sidecar |
| `audio`, but no sound sidecar | The MP4's one track: the single entry, or `mixed` when there are two |
| No readable `audio` (an older recording) | `mixed` if ffmpeg finds a sound stream in the MP4, otherwise none. `mixed` too before ffmpeg is ready |

- A recording that cannot be probed yet, because ffmpeg is not ready, is taken to have sound. A track edit saves the list of sound clips, so the answer "none" would keep the recording silent for good. A sound clip whose recording has no sound exports as silence.
- The microphone can be edited apart from system sound only when it is `a:0` of the sound sidecar (`kept_sound`). System sound is then `a:1`. Both are unfiltered.
- `sound_from` picks what the export reads for each clip. It uses the MP4's track when that already matches `removeNoise`, or when there is no separate microphone, and mixes the kept sound again otherwise. Removing noise uses the bundled model and changes only the microphone. If the model is missing, the export fails before it encodes anything.
- `push_clip_sound` builds the filter graph for both the export and the auditions, so an audition sounds as the export will. It trims before it removes noise, so only the kept stretch goes through the model.

## Export

The page sends an `ExportPlan` as URI-encoded JSON in the `x-recording-export` header. The body holds the backdrop PNG, the mask PNG and then the overlays' PNGs, joined together with their lengths in the plan. Both sides of this format are written by hand (`api.ts` and `recording_editor.rs`).

1. The page lays the video out (`recordingLayout`: at most 1920 px on the longer side, or the smaller size chosen from the menu, and even both ways as H.264 needs) and paints the backdrop and the rounded-corner mask at that size. A transparent fill exports as black, because the video has no transparency.
2. Rust resolves and probes every recording, then settles each clip's sound, before the minutes of encoding begin.
3. ffmpeg decodes each clip in turn to raw RGBA. Each frame is cut to its zoom, placed in the video box, laid over the backdrop through the mask (`Composer`), covered by the overlays, converted to the encoder's pixel format and piped into one encoder at the quality set for recordings.
4. The silent video is written to a temporary `.exporting.mp4`, and the sound is added from it. When no clip has sound, or everything is muted, the silent video is the export and has no sound track. Until it is whole, the export is the recording's `.edited.muxing.mp4`, a name of its own, as adding sound to the recording itself writes `.muxing.mp4`. `publish` then gives it the first free name, claiming that name with an empty file first, so a file that took the name while the export ran is never replaced. The finished file is `<name> (edited).mp4`, or `(edited 2)` and so on. A name is skipped while a GIF, sidecar or thumbnail from an earlier export still uses it (`unused`), or the new video would take over those edits. It joins the Library and shows in Quick Access.

Frames are read, drawn and written at the same time. `read_frames` and `FrameWriter` each have a thread and pass a few reused buffers along, so ffmpeg never waits for the drawing. One frame is drawn at a time, its rows shared among a pool of at most half the computer's cores and never more than six (`crew_size`), so the computer stays usable. The writing thread also converts each frame to the encoder's pixel format, while the next one is drawn. `benches/export.rs` times the drawing and four whole exports.

**GIF.** A GIF has at most 1280 or 640 px on the longer side (`GIF_SIDES`), 10 frames a second and 60 seconds (`MAX_GIF_MS`, also in `exportChoices.ts`), like a GIF recording, and the same `GifWriter` makes it ([recording](recording.md#gif)). `GifWriter::for_video` also leaves out changes too small to see (`VIDEO_NOISE`), because a still part of an H.264 recording is never quite still. Each pixel is compared with the colour it was last drawn from, so a slow fade still shows. A zoom or a cut would leave faint pieces of the picture before it this way. When more than a quarter of the picture changes (`MOVING_PART`), the frame is drawn whole. Smaller changes then count too (`FINE_NOISE`) until under a hundredth changes, and that frame is drawn whole as well. A GIF recording uses `GifWriter::new`, which has none of this. The GIF is written under the same temporary `.exporting.mp4` name, so the usual clean-up covers it.

**Progress.** `recording-export-progress` names its stage: `frames`, then `sound` for an MP4 that has any. It is sent when the percentage changes and at least every half second. `exportShare` turns the stages into one bar, and `timeLeftMs` estimates from the pace since the first frame, once it has two seconds to go on.

Points to preserve:

- `draw_view` must give the same picture as sampling each pixel on its own, to within one level a channel. It works out each row's and column's samples once and blends along rows, then columns. The test keeps the plain version (`sampled_view`) to compare with. A frame shown whole at its own size is not redrawn.
- The frame rate is the pointer sidecar's, then the MP4's own as ffmpeg reports it (an earlier export has no sidecar), then 30. A video from another app can have an uneven rate, whose average is too low for its quick parts. `smooth_fps` then takes the rate its frame times step at (`tbr`), or 30 or 60 when that is too fine to be a real rate.
- Frames are counted by rounding the cumulative boundaries (`frames_until`), never each clip's length, so many short pieces do not push the picture out of step with the sound and captions. A piece shorter than a frame shows only if a frame time falls inside it.
- Decoding keeps the frames before the cut (`-noaccurate_seek`), so the filter can sample the one already on screen in a slow recording. It seeks to a second before the cut (`SEEK_MARGIN_MS`), because in some files ffmpeg seeks to a keyframe that shows up to three frames after the moment asked for. The last frame is held (`tpad`) for as long as the clip runs, because a clip's length is the recording's longest track and the sound often outlasts the picture. A stretch with no frame at all, or a decoding error, fails the export.
- A video that does not name its colour matrix is read as BT.709 from HD size up (`untagged_hd`), as players read it. ffmpeg takes BT.601 for every size. Grab-it's own recordings are tagged.
- ffmpeg can read a file that was cut short, such as half a copy, and say nothing. `is_cut_short` looks for media that ends after the file does. The picture of such a file is not held and its sound is not padded, so an export that needs the missing part fails, and one that stays before it works.
- `add_sound` decodes each clip's sound with its own ffmpeg, started when its place in the output is reached, mixes them in Rust and pipes the mix into the one that adds it. One command for all of them opened the recording once a clip, decoded each from the start, and outgrew Windows' command line. Each decoder seeks to a second before its cut and trims the rest (`SEEK_MARGIN_MS`), which gives the same samples as decoding from the start.
- A sound with one channel, such as a microphone on its own on Linux, goes to both sides at its full level (`STEREO`). ffmpeg's own change to stereo makes it 3 dB quieter.
- A sound that starts after its picture keeps its place: `push_clip_sound` counts times from the cut, and `first_pts=0` fills the wait with silence.
- Each clip's sound is padded and cut to exactly the clip's length, or later clips would play early. The mux does not use `-shortest`, which could drop a last frame that starts before the cut.
- When the plan has `audio`, each audio clip is mixed over silence at its place. Without it, each clip's own sound follows the one before. Mixes are not normalised, so each sound keeps its level.
- `MIX_STALL_TIMEOUT` limits how long mixing the sound may go without progress. Closing the file, which rewrites all of it, then has no fixed limit: like a recording, it goes on while the file changes (`ffmpeg::Limit::Stalled`).
- Overlay PNGs are checked from their headers and decoded only while they show, so a long export with many captions does not hold them all in memory. Overlays are general: anything drawn over the finished frame for a time can use them.
- One export runs per window and per recording. Cancelling sets a flag that is checked between frames and while ffmpeg probes, finishes and muxes. Any failure removes the unfinished files.

## Waveforms

- `recording_waveform` returns one byte for each 10 ms from the start of the file, the loudest sample scaled to 0–255. `audio` is an index into `audio_sources`. Lanes show the sound as recorded, before noise removal.
- Peaks are cached in `waveforms/` in the app cache folder, under a hash of the sound file's path, length, modified time and stream. The name is taken before the file is read, so a file that changes meanwhile is read again next time.
- `sweep_media_caches` removes cached peaks and filmstrips that belong to no recording in the Library. It runs after the rescan at startup and after a recording is deleted, moved to the Trash or cleaned up. Those of a recording on an unplugged drive go too, and are made again when it is opened.
- A request made before ffmpeg is ready fails and starts preparing it. The lanes ask again for what failed once ffmpeg reports that it is ready.
- A lane must redraw only when its clips, peaks, view or height change. `WaveformLanes` keeps its segments' identity by comparing them as JSON, because the editor renders on every frame while playing.

## Suggest edits

- `recording_pauses` runs `silencedetect` on the separate microphone, or else on the MP4's track. A recording with system sound only, or none, has its cuts proposed from the pointer alone. Everything runs on the computer.
- `MIN_PAUSE_MS` in Rust equals the lowest **Minimum cut** in `suggestions.ts`, so the page can filter without listening again. The threshold range is also in both.
- When a recording has a pointer track, a pause counts only while the pointer is still. This uses the pointer as recorded (`CursorPath::load_recorded`). The smoothed path comes to rest well after the pointer stops and leaves before it moves, which would lose short pauses.
- A proposal carries the id of the clip it was made on (`clipId`), so a duplicated clip is cut where it was proposed. Proposals are made only on stretches the saved sequence still plays.
- While a preview of the cuts is on, `commitEdits` refuses every edit and Export is off, so an unapproved cut is never saved. **Apply** is one undo entry. Leave a preview through `endSuggestPreview`, which also stops playback, so the sequence without the cuts never starts playing by itself. **Apply** closes the panel itself instead, because the playhead is already on the timeline with the cuts and must not be moved as if they had been dropped. Captions that finish transcribing during a preview are still saved, as they do not change the timeline.
- Answers can come back late. The panel numbers its listen and audition requests and drops any that the threshold or the chosen cut has moved on from.
- `applyTimelineCuts` says which cuts it skipped and why. The panel marks them, and **Apply** counts and times only the others.
- The side panel's body is a size container. Under 285 px high, the list and **Apply** come first and the sliders scroll.
- Auditions are at most 30 seconds. **Cleaned** is refused when the microphone is not kept apart.

## Transcription

- Transcription runs on the computer with Whisper base through `rten`, following `rten-examples`' Whisper example. It hears the same sound Suggest edits does (`pause_source`). The only network request is the model download from Hugging Face, about 290 MB, at a pinned revision with a SHA-256 for each file.
- Recordings with nothing above −50 dBFS, or with no microphone or mixed sound, get an empty transcript without the model being downloaded or run. Whisper invents text over silence ("Thank you."), so segments without sound are dropped too. It also writes notes for sounds that are not speech, such as `[Music]` and `[BLANK_AUDIO]`, which `without_notes` drops. Whisper's own code forbids their tokens instead, but the base model then invents words over music in their place.
- The model is kept in `whisper-models/` in the app data folder. A file counts as present at its pinned size. If the model fails to load because a file is damaged (`LoadFailure::damaged`), the files are deleted and the next run downloads them. Other load errors delete nothing, so a lasting bug does not download 290 MB each time.
- Each download writes its own `.part-<pid>-<n>` file, because two windows can download at once. Cleaning up old parts holds the `ACTIVE_PARTS` lock for the whole walk, so it cannot delete one that has just started.
- The pinned `tokenizer.json` lacks the `ignore_merges` field that `rten-text` requires. It is filled in in memory; the file on disk must keep matching its checksum.
- Whisper's times are coarse, and its word times often collapse onto one instant. `place_words` gives every word some time inside its segment, and `fit_to_voice` then shrinks the segment to the voice in it. A word that would run from one stretch of voice into the next keeps only its longest part, or its caption would stay through the pause. Voice is judged against about 30 s of the sound around it, so neither a loud knock elsewhere nor steady hiss misleads it. `timedWords` in `captions.ts` repeats the placing for transcripts saved before Rust did it.
- Whisper names a language for every sound, silence included. `read_windows` therefore starts a second before the first voice, and keeps the language only once a window has given words with voice under them. Later windows then use that language.
- Whisper closes a sentence with a time, and goes on from there in the next window. It often leaves the time out when someone talks past the end of the 30 s window. `segments_from_steps` then keeps the text as one segment as long as the window, as Whisper's own code does. A phrase that repeats until the tokens run out is a fault of the model: `without_loop` keeps what came before it and the phrase once, or nothing if there was hardly anything else.
- A window may use all the tokens the decoder has room for after the prompt (`MAX_TOKENS`). Whisper's own limit is half of that, as it keeps the other half for earlier text, which Grab-it does not give it. Scripts such as Tamil take so many tokens that the half ran out after about 15 s of speech, and the rest of the window was lost.
- Two times in a row, or text after the last time, mean that there is more to hear. `read_windows` goes on from that time in a window of any length, as long as there is voice after it (`said_all`). A window shorter than 30 s that ends with a single time is finished.
- The result is written to `<name>.transcript.json`, whose format is in [saved data](../standards/saved-data.md). The page reads a saved transcript, even an empty one, in preference to running Whisper again. Editing captions never changes it.
- `TranscribeState` holds the file each window transcribes, because the Library can change it meanwhile. A rename runs inside `follow_rename`, so the transcript is saved under the new name even though the editor closed. Delete, Trash and cleanup cancel the run (`cancel_for`), and `save` checks for that and writes under the same lock, so no transcript is left behind.
- Cancelling sets the window's flag, which is checked between tokens, windows and download chunks. Recordings already finished keep their new cues.

## Captions

- `cuesFromTranscript` splits segments into cues of at most two 42-character lines and 6 s, and ends a cue at 200 ms of quiet. Transcribing again replaces the cues, after a confirmation.
- `paintCue` draws both the preview and the PNGs the export burns in, so they match. Paint captions nowhere else. WebKit takes a canvas's font smoothing and digit width from its place in the page, so `cuePng` keeps its canvas in the page, hidden, while it paints. Font size follows the smaller of the height and 9/16 of the width, so narrow videos get smaller text, and `fitCueLines` steps the size down before it uses a third line.
- Text is measured and broken by grapheme, never inside an emoji or a combining sequence. A word from the model can itself start inside one, so `wholeLetters` joins such a piece to the letter before. Scripts written without spaces are split by character, in both `is_unspaced` (`unspaced.rs`) and `UNSPACED`, which cover the same characters. Full-width punctuation takes no space on either side, whatever is beside it. Whisper often writes a plain comma or stop in Chinese, and that takes none between two Chinese or Japanese characters.
- A cue shows only the words its clip still plays (`shownText`), so words that were cut out are not in the preview, the export or the subtitles. `spoken` gives each word its time, by its share of the letters, as `fit_to_voice` places them. The text as it is now is matched to it letter by letter, so corrected words keep their place. Clips that play on from each other count as one. The caption row and the text field show the whole text, because that is what is edited. Older sidecars have no `spoken`: the editor finds it again from the transcript (`withSpoken`).
- Cues follow Video 1's picture. When sound is moved on its own track, its captions stay with the picture.
- **Save subtitles…** writes SRT or WebVTT, chosen by the extension, in the exported sequence's time. It wraps at 42 characters rather than the measured width, because players size subtitles themselves. `-->` is shortened in SRT text, `&`, `<` and `>` are escaped in WebVTT, and blank lines are dropped, since each would break the file. It does not depend on **Burn in captions**.
