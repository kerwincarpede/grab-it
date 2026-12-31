---
title: Tracks and sound
description: Add video and audio tracks, lay recordings over each other, set the volume, unlink a recording's sound and move it in time, and lock tracks you don't want changed.
sidebar:
  order: 7
---

The timeline shows the pictures and the sound on separate, named tracks. **Video 1** holds the clips in order. **Audio 1**, below, holds each recording's sound as one clip. A recording without sound has no clip there. Track names stay in sight on the left as you scroll.

## Linked sound

A recording's sound starts out linked to its picture. Linked clips have a coloured left edge and are edited together: split, trim, reorder, duplicate or delete the picture and its sound changes the same way, at the same moment. A trim moves both by the same amount, so when one of them can't go as far, neither does.

## Volume and mute

- **One clip**: select it. Under the preview, drag the volume slider, or click the speaker to mute the clip. Clicking a picture sets the volume of the sound linked to it.
- **A whole track**: click the speaker beside the track's name to mute it, or click the name to show the track's volume slider.

You hear the change as you drag, and the export plays at the same level. A clip's volume and its track's multiply: 50% on both plays at a quarter. The volume goes from silent to 100%, the level it was recorded at; it can't make a recording louder. A clip that plays below full volume shows its level on the timeline, and splitting or duplicating it keeps the volume.

A recording's microphone and system sound share one clip, so they are turned down together.

## Unlink, move and link again

1. Click the sound clip on **Audio 1**.
2. Click **Unlink** under the preview.
3. Drag the sound clip left or right to move it in time.

While you drag, the clip snaps to the playhead, the edges of other clips and the start, when it comes within a few pixels of one. To turn snapping off, press `Shift` after you start dragging: `Shift` held as you press the clip adds it to the selection instead.

To link clips again, click one, `Shift`-click the others, and click **Link**. With one recording, clicking its sound clip is enough: its picture counts as selected too. Link needs two or more clips, at most one of them on **Video 1**. Linked clips play together, so sound linked to a picture moves to the picture's start, and sound clips linked only to each other move to the earliest one's start. If that would put a clip over another, nothing is linked and a note over the preview says why. Linked sound can't be dragged on its own: unlink it first.

With one recording, unlinked sound keeps playing at the same moment of the recording when you move its trim start. Sound the trim hides comes back when you move the start out again.

## Add and remove tracks

Click **Track** in the top bar, then **Add video track** or **Add audio track**. A new video track goes above the others; a new audio track goes at the bottom. An empty track you added has a cross beside its name to remove it. **Video 1** and **Audio 1** always stay.

## Lay one recording over another

1. Add a video track, or click the name of one you added, so it is chosen.
2. Move the playhead to where the recording should start.
3. Click **Recording** and pick it from the list.

The recording goes on the chosen track at the playhead, with its sound linked on the first audio track that has room, or on a new one. Drag a clip onto another track of its kind to move it there: the track under the pointer lights up as you drag. Clips never overlap on one track, so a place where one would turns red, and letting go there changes nothing.

Where video tracks overlap, the highest one shows and covers the ones under it completely. Where no video track has a clip, the picture is black. The export ends with the last video clip, and every sound clip under it plays, mixed together.

## Rename and lock a track

- Double-click a track's name to rename it. Press `Enter` to keep the name or `Esc` to cancel.
- Click the padlock beside a track's name to lock it as it is, and again to unlock it. Splitting at the playhead, deleting and [suggested cuts](/grab-it/video-editor/suggest-edits/) leave a locked track alone, and its clips can't be selected or dragged. While **Video 1** is locked its clips can't be trimmed, moved or deleted.

## Split and delete with tracks

- **Split** with nothing selected cuts every eligible clip at the playhead. With a clip under the playhead selected, it cuts that clip and the clips linked to it; with a clip elsewhere selected, it cuts the clip under the playhead and its linked clips. If a clip at the playhead is locked, its linked clips are left whole too.
- On **Video 1**, **Delete** removes the selected clip and its linked clips, then closes the stretch it took. Deleting a gap closes it the same way. A clip that isn't linked and lies over that stretch stays whole where it is, while clips that start after it move up. If they would then overlap, or a locked clip would change, the editor says why and leaves the timeline alone.
- On another track, select a clip and click the bin or press `Delete`. This removes the clip and its links without shifting other clips. If a linked clip is on **Video 1**, it leaves a gap; the last clip on **Video 1** cannot be deleted. Unlock or unlink first if a linked clip prevents deletion.

Zooms go on the picture that is showing, including a clip on an upper track. Captions still follow **Video 1**, even where an upper track covers it.

## Hear and export it

When sound is unlinked or moved, the preview plays every sound clip at its place, all together, gaps included, and the pictures are muted. While you preview [suggested cuts](/grab-it/video-editor/suggest-edits/), the sound tracks show and play with the cuts too. [Export](/grab-it/video-editor/export/) mixes the same sound clips at the same places, so the new MP4 sounds like the preview. **Remove background noise** still applies to each clip's microphone.
