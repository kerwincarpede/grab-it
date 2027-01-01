---
title: Your first capture
description: Capture a region or a window, then copy, annotate or pin it from the Quick Access card.
sidebar:
  order: 1
---

When Grab-it starts it **doesn't open a big window**. It sits quietly in your system tray (menu bar on macOS), ready when you need it. The very first time, a short **Welcome** window lists your hotkeys and has a **Capture a region now** button. Give it a try.

1. **Press `PrintScreen`** (on macOS: **`⌘ ⇧ 2`**). The screen freezes and dims.
2. **Drag** over the part you want. A magnifier shows the exact pixel under your pointer, so you can line things up perfectly.
   - Or just **click a window** to grab the whole window.
   - Hold **Shift** for a perfect square, or **Space** to move the selection around.
   - **Esc** or right-click cancels.
3. **Let go.** That's it!

Your capture is now:

- **on your clipboard**, ready to paste into Slack, an email, a doc or a ticket,
- **saved** as a PNG in `Pictures/Grab-it/originals` by default, named after the moment you took it (`2026-11-15 14-05-09.png`), and
- shown on a **Quick Access** card in the corner of your screen.

On macOS, Grab-it offers PNG first when you copy an image. It also offers TIFF for apps that need it.

See [Region](/grab-it/capture/region/) for everything the overlay can do.

## The Quick Access card

The card offers what you most likely want next:

| Button | What it does |
| --- | --- |
| **Copy** | Copies the capture again, with your edits if you have made any |
| **Annotate** | Opens it in the [editor](/grab-it/image-editor/) (clicking the preview does too) |
| **Pin** | Floats it above your other windows, with your edits if you have made any |
| 📁 / 🗑 | Shows it in its folder, or deletes it. **Undo** brings it back for a few seconds, then it moves to the Trash (the Recycle Bin on Windows) |

Drag the **Quick Access** thumbnail into another app to share the original PNG. A short click still opens **Annotate**. The shared PNG does not include annotations or backdrops.

The card fades away on its own after a few seconds. Rest your pointer on it to keep it around. Missed it? The tray's **Show last capture** brings it back.

If a capture is saved but can't be added to the [Library](/grab-it/library/), because the disk is full for example, the card says so, whatever **After a capture** is set to. Grab-it tries again the next time it starts.

Want something other than the card after each capture? **After a capture** in [Settings](/grab-it/reference/settings/) can open the editor straight away instead, or do nothing at all (the capture is still saved, and copied unless you turned that off).
