---
title: Timeline and trim
description: Play, pause and seek a recording, cut its start and end, and split, duplicate and delete parts of it.
sidebar:
  order: 1
---

Under the preview are the play button, the time (`0:04.25 / 0:31.70`, to a hundredth of a second) and the timeline. The time counts from the start of the part you keep.

The ruler along the top marks the time, and shows finer steps as you zoom in. **Video 1** shows pictures from the recording, so you can see where things happen. Each piece on the timeline is labelled with the stretch of its recording it plays, like **0:10–0:18**.

## Play and seek

- Press `Space`, click the play button, or click the video to play and pause.
- Click or drag along the ruler or the recording to move the playhead and show that frame. Once the timeline holds clips, use the ruler.
- `←` and `→` step one frame, or a second with `Shift`. `Home` and `End` go to the start and the end.

Playback runs only over the part you keep: it stops at the trimmed end, and pressing play there starts again from the trimmed start. The playhead can't be moved into the trimmed-away parts.

`Space` plays and pauses whatever you clicked last. Only a text field, an open menu, or a button you reached with `Tab` keeps it for itself.

## Zoom and scroll

To work on a few seconds at a time, zoom the timeline in. Every row zooms with it, so everything stays lined up with the playhead.

- **Zoom in**, above the timeline on the right, doubles the zoom, so you see half as much of it, up to 400 pixels a second. **Zoom out** halves it. The playhead stays where it is on screen, or the middle of the view when the playhead is out of sight.
- Hold `Ctrl` (`⌘` on macOS) and scroll over the timeline to zoom in or out at the pointer.
- **Fit** shows the whole timeline again.

When zoomed in, scroll the timeline sideways with its scrollbar, a sideways swipe on a trackpad, or `Shift` and the scroll wheel. Clicking, dragging handles, clips and zooms works the same at any zoom. While playing, the timeline moves on by itself to keep the playhead in view, through gaps too.

The zoom isn't saved: the timeline fits again when you open the editor next time.

## Trim

The handles at each end of the recording on **Video 1** set where the clip starts and ends. The parts outside them are dimmed, and are left out of the export.

- **Drag a handle** to move it. The preview shows the frame at the handle as you drag, so you can find the exact moment.
- **With the keyboard**, click or `Tab` to a handle, then use the arrow keys to move it a tenth of a second, or a whole second with `Shift`. `Home` and `End` move it all the way to the start or the end.

The handle's tooltip shows its time. The status bar shows how long the trimmed clip is.

A clip is at least half a second long: the handles stop that close together. To keep the whole recording again, drag both handles back to the ends.

The trim is saved when you let go of a handle, like every other edit, and the editor opens at the trimmed start next time. To put the handles back where they were, [undo](/grab-it/video-editor/#undo-and-redo) the trim.

## Split, duplicate and delete

To cut a mistake out of the middle of a recording, split it on each side of the mistake and delete the part in between.

- **Split** in the top bar, or `S`, cuts the clip under the playhead in two at the playhead. Each part is at least half a second long, so **Split** is off closer than that to either end of a clip. After the first split the timeline shows the clips end to end, as when you [join recordings](/grab-it/video-editor/join-recordings/).
- Click a clip to select it, or `Tab` to it and press `Enter`. Its buttons show under the preview: **Duplicate**, or `Ctrl D` (`⌘ D` on macOS), puts a copy of it right after it. Sound you [unlinked](/grab-it/video-editor/tracks/) from the clip isn't copied.
- **Delete**, or `Delete`, removes the selected clip and closes up the space it leaves, so what came after moves up.
- **Leave gap**, or `Shift Delete`, removes the selected clip and leaves a gap of the same length, so everything after it stays where it was.

A gap shows on the timeline as an empty block. It plays as the backdrop with a black video box and no sound, in the preview and in the export. Click a gap to select it, and press `Delete` or click **Delete** to close it. Gaps side by side become one gap.

A recording's sound is linked to its picture on **Audio 1**, so it is split, copied and deleted with it. With tracks, **Split** with nothing selected cuts every track at the playhead; see [Tracks and sound](/grab-it/video-editor/tracks/).

The last clip can't be deleted. Zooms stay on the moment of the recording they were made on, whatever you split, copy or delete. Each of these edits is saved at once, and you can [undo](/grab-it/video-editor/#undo-and-redo) it.

## Sound

The status bar names the recording's sound:

- **Microphone · System sound**, or just one of them, when the recording [kept its sound apart](/grab-it/recording/options/#sound-kept-apart).
- **Mixed sound** when the microphone and system sound are mixed into one track, so they can only be edited together. Recordings made before Grab-it kept the sound apart show this, and so does one whose separate sound file couldn't be saved. Hover over it to see why.
- Nothing for a silent recording.

### Waveforms

At the bottom of the timeline, each kind of sound gets its own lane with its waveform, so you can see where someone speaks and where they pause without scrubbing:

- **Microphone** and **System sound** when the recording kept its sound apart, or **Mixed sound** for one track of both (hover over its name to see why).
- In a joined sequence there is a lane for each kind any clip has, in that order. Each clip draws its own recording's sound at its place on the timeline; gaps, and clips without that kind of sound, stay empty.
- For a single recording, the waveform covers its whole length, and the ends you trimmed away are dimmed like the timeline.

The waveforms zoom and scroll with the timeline and follow clips as you trim, move or preview them. They show the sound as recorded, before background noise is removed.

Grab-it reads a recording's sound the first time it's shown, which can take a moment for a long one; meanwhile its lane says **Reading sound…**. After that it's remembered, so it shows at once. If the sound can't be read, the lane says **Waveform unavailable**: hover over it to see why.

Drag the bar under the lanes to make them taller or shorter, or focus it and press `↑` or `↓`. Their height, like the zoom, is kept only while the editor is open.

## Keys

`Tab` moves from one clip, zoom or caption to the next without selecting it. The keys below act on the one you've reached, and the controls under the preview on the one you've selected.

| Key | Where | What it does |
| --- | --- | --- |
| `Space` | Anywhere but a text field, an open menu or a button reached with `Tab` | Play or pause |
| `←` `→` | Anywhere but a control or something selected | Move the playhead one frame, or 1 s with `Shift` |
| `Home` / `End` | Anywhere but a control | Move the playhead to the start or end |
| `Ctrl` (`⌘`) + scroll | The timeline | Zoom it in or out at the pointer |
| `←` `→` (`↑` `↓`) | A trim handle | Move it 0.1 s |
| `Shift` + arrow | A trim handle | Move it 1 s |
| `Home` / `End` | A trim handle | Move it to the start or end |
| `←` `→` | A zoom | Move it 0.1 s, or 1 s with `Shift` |
| `Delete` / `Backspace` | A zoom | Delete it |
| `Enter` | A clip, zoom or caption reached with `Tab` | Select it |
| `Esc` | A clip, zoom or caption | Deselect it |
| Arrow keys | The zoom area | Move it a little, or more with `Shift` |
| `S` | Anywhere but a control | Split the clip under the playhead |
| `Alt` + `←` `→` | A clip | Move it earlier or later |
| `Ctrl D` (`⌘ D`) | A clip | Duplicate it |
| `Delete` / `Backspace` | A clip | Delete it and close the space, unless it's the last |
| `Shift Delete` | A clip | Delete it and leave a gap, unless it's the last |
| `↑` `↓` | The bar under the waveforms | Make them shorter or taller |
| `Delete` / `Backspace` | A gap | Close it |
| `Enter`, or double-click | A caption | Edit its text |
| `Esc` | Anywhere | Close the panel beside the preview, or with none open deselect everything |

See [Zooms](/grab-it/video-editor/zooms/) for the zoom row, and [Join recordings](/grab-it/video-editor/join-recordings/) for clips.
