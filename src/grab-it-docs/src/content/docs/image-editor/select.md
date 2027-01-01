---
title: Select
description: Pick, move, resize, restyle, duplicate and delete what you've drawn.
sidebar:
  order: 10
---

**Key: `V`**

Select is for changing what you've already drawn. Click a shape to select it; click an empty part to deselect. Thin lines don't need a precise click: close is enough. Inside a rectangle or ellipse without **Fill**, a click selects what's underneath, or the shape itself when nothing is.

![A selected rectangle with its handles.](../../../assets/image-editor/select.png)

A selected shape shows handles:

- **Drag the shape** to move it.
- **Drag a handle** to resize it. Text, step badges and stamps resize from their corners only, keeping their shape.
- **Stamps** also have a handle that turns them. See [Stamp](/grab-it/image-editor/stamp/).
- **Arrows and lines** have their own handles instead: one on each end, and one in the middle that bends the line into a curve. See [Arrow](/grab-it/image-editor/arrow/).

On a small shape the handles stand clear of it, so there is always room to drag the shape itself.

## Past the edge

What reaches past the edge of the screenshot is left out when you copy or export. While you work, that part shows faded, so you can see it and drag it back. To keep it in the picture instead, turn on [Fit canvas](/grab-it/image-editor/rotate-flip-resize/#fit-canvas). When something you draw or move first lands past the edge, the status bar says so and has a **Fit canvas** button.

## Without a mouse

Press `V`, then `Enter` to select the next shape, or `Shift + Enter` for the one before. `Alt/⌥` and the arrow keys resize it. See [Draw without a mouse](/grab-it/image-editor/mark-it-up/#draw-without-a-mouse).

## Select several

- **`Shift`-click** a shape to add it to the selection, or to take it out.
- **Drag on an empty part** to draw a box, and everything it touches is selected. Hold `Shift` to add to what's already selected.
- **`Ctrl/⌘ + A`** selects everything you've drawn.

With several selected, moving, nudging, duplicating, deleting, restyling and changing the order all act on the whole set, as one step you can undo.

## Change it

With a shape selected:

| To | Do this |
| --- | --- |
| Change its colour, width or options | Pick them in the top bar, or press `1`–`7`, `[` or `]` |
| Nudge it | Arrow keys: 1 pixel, or 10 with `Shift` |
| Duplicate it | `Ctrl/⌘ + D`: the copy lands a little down and to the right, selected |
| Delete it | `Delete`, `Backspace`, or the trash button in the top bar |
| Bring it forward or send it backward | **Bring forward** and **Send backward** under **More** (**⋯**) in the top bar, or `Ctrl/⌘ + Alt + ]` and `Ctrl/⌘ + Alt + [` |
| Bring it to the front or send it to the back | **Bring to front** and **Send to back** in the same menu, or `Ctrl/⌘ + Alt + Shift + ]` and `Ctrl/⌘ + Alt + Shift + [` |
| Deselect it | `Esc` |

You don't always need Select: something you've just drawn stays selected, and with any drawing tool a drag that starts on the selected shape, or on a filled one, moves it. A drag that starts on the edge of a line, an arrow, a spotlight or an unfilled box that isn't selected, or inside that box, draws instead, so you can start a new shape right against an old one. A plain click on the edge selects it. Picking another tool deselects, so nothing you can't see gets restyled or deleted.

Every change is one step you can undo with `Ctrl/⌘ + Z`. A run of nudges counts as one step.
