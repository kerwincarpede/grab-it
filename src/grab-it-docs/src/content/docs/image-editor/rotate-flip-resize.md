---
title: Rotate, flip and resize
description: Turn the screenshot a quarter turn, mirror it, make room around it, or change its output size.
sidebar:
  order: 31
---

## Rotate and flip

The turn and flip buttons are under **More** (**⋯**) in the top bar, or in the bar itself when the window is wide enough:

| Button | Key | What it does |
| --- | --- | --- |
| **Rotate left** | `Ctrl/⌘ + [` | A quarter turn anticlockwise |
| **Rotate right** | `Ctrl/⌘ + ]` | A quarter turn clockwise |
| **Flip horizontal** | | Mirrors it left to right |
| **Flip vertical** | | Mirrors it top to bottom |

Your annotations and crop turn and mirror with the screenshot, so everything stays where you put it. Text and step numbers stay upright and readable. After a quarter turn the view fits the screenshot again, since its width and height have swapped.

Each turn or flip is one step you can undo. The flip buttons stay highlighted while the screenshot is mirrored.

## Resize

**Resize**, beside them, changes the size of what you copy and export. Click it and set:

- a **Width** or **Height** in pixels: the other follows, since the aspect ratio stays locked,
- a **Percent**, from 10% to 400%,
- or one of the presets: **25%**, **50%**, **75%**, **100%** or **200%**.

Typing shows the other fields change as you go; press `Enter` or leave the field to keep it. The note at the bottom of the panel shows the size you're resizing from.

Resize scales the whole result, backdrop included. While it's set, the **Resize** button stays highlighted and the status bar shows the **Output** size. Set it back to 100% to undo it, or use `Ctrl/⌘ + Z`.

## Fit canvas

A label or an arrow often needs more room than the screenshot has. Draw it past the edge and that part shows faded, because it would be left out. Click **Fit canvas**, under **More** (**⋯**) or in the bar itself, and the canvas grows to take in everything you've drawn, with a small margin around it. It keeps fitting as you move things, and shrinks back when you turn it off.

- It starts off, and is kept with that screenshot only.
- The added room stays transparent in a PNG and white in a JPEG. A thin line in the editor shows where the canvas ends; it's never copied or exported.
- With a [backdrop](/grab-it/image-editor/backdrop/), the backdrop shows through the added room. The screenshot keeps its own rounded corners and shadow, and what you've drawn past it lies straight on the backdrop.
- [Blur](/grab-it/image-editor/blur/) and [Spotlight](/grab-it/image-editor/spotlight/) add no room, since they only act on the screenshot.
- A [crop](/grab-it/image-editor/crop/) decides the size itself, so the button is greyed out until you reset the crop.

## In what order

When you copy or export, the editor builds the image in this order: the [cut-out strips](/grab-it/image-editor/cut-out/), then the [crop](/grab-it/image-editor/crop/), then rotate and flip, then the [backdrop](/grab-it/image-editor/backdrop/), then resize. So the crop turns with the screenshot: a 16:9 crop comes out 9:16 after a quarter turn. And a 50% resize halves the backdrop's padding too.
