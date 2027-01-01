# Image editor

The image editor annotates a saved screenshot, keeps the edits in a sidecar beside it, and flattens them into an image only for Copy, Pin and Export. This page covers the editor window, the annotations sidecar, the render pipeline, Blur private details, and the pieces other windows reuse.

## Files

Paths are under `src/grab-it/`.

| Path | What it owns |
| --- | --- |
| `src-tauri/src/editor.rs` | `EditorState`, sidecar reads and writes, added images, preset images, copy and export encoding |
| `src-tauri/src/save_dialog.rs`, `src/app/exportDialog.ts` | The export dialog that the image editor, Library and guide share |
| `src-tauri/src/faces.rs` | Face detection for Blur private details |
| `src/editor/EditorWindow.tsx` | The window: the Konva stage, pointer and keyboard handling, the live preview, output actions |
| `src/editor/view.ts` | Fitting, zooming and panning, telling a mouse wheel from a trackpad, and the hit band |
| `src/editor/selection.ts` | What a marquee touches, and every change to a set of shapes |
| `src/editor/moveSet.ts`, `rough.ts` | Moving a set of shapes without rendering them, and the coarse stand-in for a blur |
| `src/editor/barLayout.ts`, `useFold.ts`, `Fold.tsx`, `panelPlace.ts` | Keeping the top bar on one row, and its panels inside the window |
| `src/editor/draftStyle.ts`, `TextDraftBox.tsx` | The box that text is typed in |
| `src/editor/model.ts` | The document types (`Annotations`, `Shape`, `Backdrop`, `Cut`), presets and `canvasBounds` |
| `src/editor/canvas.ts` | `docCanvas`: how big the canvas is, `pictureIn`: where the pictures on it lie, and what of the drawing lies past it |
| `src/editor/Outside.tsx`, `outsideScene.ts` | The faded view of what lies past the canvas |
| `src/editor/sidecar.ts` | Parsing and serializing the sidecar |
| `src/editor/useAnnotations.ts`, `history.ts` | Loading, undo and redo, autosave |
| `src/editor/tools.ts` | Pure shape and crop operations: drawing, resizing, restyling, snapping |
| `src/editor/orient.ts` | Rotation, mirroring, scale, and conversion between capture pixels and display space |
| `src/editor/cut.ts` | Cut-out strips: the joined image, and moving shapes through cuts |
| `src/editor/ShapeNode.tsx` | Every annotation as a Konva node, for the editor and `renderCapture` |
| `src/editor/ShapeInside.tsx` | What Select can grab inside an unfilled box or a picked spotlight |
| `src/editor/flatten.ts` | Export area, backdrop layout and painting, resampling, encoding |
| `src/editor/render.ts`, `renderCapture.tsx` | Rendering a saved capture with its edits, without an editor window |
| `src/editor/redact.ts` | Finding private details and words in OCR boxes |
| `src/editor/cover.ts` | How strong a blur must be to hide the text under it |
| `src/editor/keyDraw.ts` | Where a shape or crop made with the keyboard goes, and how the keys resize it |
| `src/editor/preferences.ts`, `useEditorPreferences.ts` | The remembered tool, styles, widths, presets and favourite colours |
| `src/editor/aiAnnotate.ts`, `AiAnnotatePanel.tsx` | Previewing and applying AI suggestions |
| `src/editor/arrowStyles.ts`, `stamps.ts`, `callout.ts`, `magnify.ts`, `pointer.ts` | Geometry of the more complex shapes and of the captured pointer |
| `src/editor/edges.ts`, `textBand.ts` | Finding lines to snap to, and the line of text under a highlighter stroke |

`segmentation.rs` is not part of the editor: it cuts the person out of the webcam picture. See [recording](recording.md).

## Windows

- Each editor window is labelled `editor-<n>` and runs the `#/editor` route. `EditorState` maps the label to the capture it shows, and every command finds its capture from the calling window's label, never from a path the page sends.
- `windows::show_editor` brings an existing editor to the front rather than opening a second one on the same capture. `EditorState::label_for` compares canonical paths, because the save folder's spelling and the library's canonical path can differ (symlinks, `..`, `\\?\` on Windows). Finding the editor and taking the capture for a new one are one step (`EditorState::claim`), since two requests can arrive at the same moment.
- A new editor opens at 1200 × 800, or at the size the last one was left at (`editor.windowSize`), held to the work area of the monitor it opens on. Only a size the user chose is remembered: never a maximised, minimised, full-screen or screen-filling one, nor one that was only held to a small screen. Only the size is kept, so a monitor that has gone cannot place a window out of reach. On Linux the size comes from GTK (`windows::content_size`), because under Wayland tao counts the title bar and shadow that GTK draws, and each new window would be larger by both.
- A second editor opens 28 px down and right of the last one, and starts again at the corner when it would not fit. Where the desktop places windows itself (Wayland), it is left alone.
- An editor reads its sidecar once and does not reload it. Two editors on one capture, or another writer changing the sidecar of an open capture, would overwrite each other. Deleting or renaming a capture destroys its editor first, for the same reason.
- **Previous capture** and **Next capture** step through images in Library order (`Library::neighbour_image`), ignoring the Library window's search and filters. The order of a step matters:
  1. `freeze` stops edits and writes the pending one. If that write fails, the editor stays on the capture with the edit.
  2. `editor_step` points the window at the neighbour and answers `moved`. If another editor already shows the neighbour, it comes to the front instead and the answer is `focused`.
  3. After `moved`, `EditorWindow` remounts `CaptureEditor` under a new `key`, so no image, history or request result carries over. After anything else, `thaw` allows edits again.

  Without the freeze, an edit made while the step is under way would be saved to the next capture's sidecar.
- State that finishes after an `await` (`privateFor`, `aiSuggestions`, `wordsFor`, `storedFor`) is kept with the capture path it belongs to. Work that commits after an `await` reads `docRef`, not the `doc` its closure saw.

## The document

`<name>.annotations.json` holds one `Annotations` object: `version` (1), `shapes`, `crop`, and the optional `cuts`, `backdrop`, `rotation`, `flipX`, `flipY`, `scale`, `pointer` and `fitCanvas`. The original PNG is never written. The compatibility rules, and the name used for a picture that is not a PNG, are in [saved data](../standards/saved-data.md).

- **Two validators.** Rust (`validate_annotations`) checks only the version and that `shapes` is a list. `parseAnnotations` checks everything else.
- **An unknown version or unreadable file is an error**, and `useAnnotations` writes nothing until a document has loaded, so such a file is never overwritten.
- **Bad parts are dropped one by one.** An unknown shape, a stamp this build does not bundle, or a malformed cut or backdrop field is skipped without failing the rest, and an out-of-range backdrop size is clamped. What is skipped is also missing from the next save, so editing a capture in an older build loses the newer build's shapes.
- **Optional fields are written only when set**, and absent always means the behaviour from before the field existed. Turning an option off deletes its field, so a plain shape matches one saved by an older version.
- **`doc.shapes` is the drawing order**, back to front. Step badges are numbered by their order in it, except those with their own `number`, which are neither renumbered nor counted. When reordering swaps two counted badges, `reorderShape` stamps an `order` on the badges so each keeps its number. Guides set `number`; see [capture](capture.md).
- **The guide owns a badge's `number`.** A guide can renumber a capture while the editor has it open, so `editor_save_annotations` keeps the number already in the sidecar, and `useAnnotations` takes new numbers into its whole undo history when the Library changes.
- **The presence of the sidecar marks a capture as edited** for the Library's thumbnails, Copy and clean-up, so do not write one without a change. When a capture opened without a sidecar is undone back to where it started, `saveAnnotations(null)` removes the sidecar and its thumbnail (`clear_annotations`).
- Rust writes the sidecar to a temporary file and renames it, then emits `LIBRARY_CHANGED_EVENT` so the Library and hub redraw the thumbnail.

Shapes whose stored fields are not obvious:

| Shape | Fields |
| --- | --- |
| `arrow`, `line` | `points` holds the two ends. `control` is an optional quadratic control point. An arrow's `arrowStyle` names a preset, and absent or unknown means Classic. An Elbow's `elbow` (`axis`, `at`) places its middle segment, which is centred when absent. |
| `highlighter` | `strokeWidth` is the drawn thickness, not the width picked (`highlighterWidth`). `band` is the height of the text line it was fitted to, kept so restyling keeps the fit. |
| `text`, `callout` | `x`, `y` is the corner of the text, not of its pill or bubble, so changing the look does not move it. `background` wins over `textStyle`. A callout's `tail` is where its tip points. `text` may hold line breaks; `lineHeight` is then written with it. |
| `blur` | `pixelSize` is the strength, in capture pixels, of both Pixelate and Smooth. `mode` is absent for Pixelate and `"blur"` for Smooth. Solid is `solid: true` beside the others. |
| `magnify` | A square `width` × `height` box; `spot` is the centre of the enlarged pixels and `zoom` is a whole number from 2 to 6. |
| `image` | `src` is a plain file name in `<name>.assets/`, never a path. |
| `stamp` | `x`, `y` is the centre, `size` the longer side, and `rotation` degrees clockwise. Only icons and the keycap have `color`, and only the keycap has `label`. |

Solid is a field of its own, not a third `mode`, because an older build drops a blur whose `mode` it does not know, and would then show what the blur hid. It keeps a field it does not know and draws the blur pixelated. For the same reason the lines of a text stay in the one `text` field, which an older build draws as Konva breaks it.

### History and saving

- An undo step is a whole document, and `commit` ignores a document identical by reference. Operations therefore return the same object when nothing changed (`restyleShape`, `withPointer`, `reorderShape`); breaking that adds empty undo steps and needless saves.
- Drags on the canvas preview in separate state (`bending`, `spotting`, `tailing`, `moving`, `draggedBy`, `cropEdit`) and commit once when released.
- A run of nudges of one shape also goes through `preview`, and settles as one undo step once the arrow keys rest.
- **A set moves without being rendered.** `beginSetMove` finds the Konva nodes of the set once, and `shiftSet` moves them on each step of a drag or nudge; the document changes once, at the end. Rendering hundreds of shapes on every move took most of the frame. Magnify and Spotlight still go through React, because what they draw depends on where they are, and so do blurs under a spotlight, which shade their own part.
- The document is therefore behind the screen until a run of nudges ends. `endNudges` commits it when the keys rest, and also before any other press, key or wheel (`FINISHING`), before stepping to another capture, and before the last save on closing (`finishEdits`). Anything new that reads the document while a set may be moving must call it first.
- The colour pickers and the Backdrop panel's sliders change the document as they go, through `preview`. The first preview adds an undo step and the next ones replace it, until `settle` or any other edit ends the run. A colour picker does not say when it closes, and its panel can go before it loses focus, so an unsaved preview could be lost.
- A crop is held to the canvas when the document is read (`cropInside`), not when a shape is deleted. Undo of a deleted image therefore gives the whole crop back.
- `adopt` replaces the document without an undo step. It applies the automatic backdrop to a capture that has no sidecar yet, unless the user has already done something.
- Autosave waits 400 ms (`AUTOSAVE_DELAY_MS`). Writes run one after another, and a failed one stays pending: it is tried again every 5 s (`SAVE_RETRY_MS`) and with the next edit. One that fails while newer edits wait to be written is given up, or its retry would replace them.
- Closing a Tauri window destroys the webview without unmounting React, so the close request is held until `flush` finishes. Unmounting alone would lose the last edit. `beforeClose` (`src/app/closing.ts`) first takes the focus from the field being typed in, since fields commit when they lose it. If the save fails, the first close is refused and the status bar says so; closing again before a save succeeds discards the edits, so a full disk cannot trap anyone in the window.

## Coordinate spaces

- **Original pixels** are the PNG's. OCR words, faces, AI suggestions and the captured pointer from `meta.json` arrive in them. Move them with `rectsThroughCuts`, `pointThroughCuts` or `pointerThroughCuts` before use, and move a click back with `pointBeforeCuts`.
- **A photo can carry a turn in its EXIF data**, and its original pixels are then those the page shows, turned upright. Rust has to read words and faces, and send **Annotate with AI**, from the same way up (`open_as_shown`), or a blur covers another place. The webviews differ, so `page_turns` follows them: all turn a JPEG, WebKitGTK turns nothing else, WebView2 also turns a PNG, and WKWebView turns every format. The Library reads text from the unturned file, so `capture_lines` does not use its boxes for such a picture.
- **Capture pixels** are the pixels of the joined image, which is the original after its cuts. Shapes, `crop` and an edited pointer are stored in them. Each cut's `start` and `end` are in the image left by the cuts before it, so cuts must be applied in order.
- **Display space** is the joined image turned clockwise by `rotation`, then mirrored, with the capture's top-left corner at 0, 0. Crops, crop ratios, snapping, strips and text boxes are worked out here, so that a 16:9 crop looks 16:9 however the capture is turned. The results are converted back with `toCapture` and `cropToCapture`.
- **Screen pixels** are display space times `view.scale`. Distances meant for the hand, such as `CROP_SNAP_PX` and `STRAIGHTEN_SNAP`, are divided by the scale.

The Konva group named `oriented` applies the turn and mirror (`groupTransform`), so its children use capture pixels. Text, badges and stamps undo it about their own centres (`uprightTransform`) and always read upright. `textCorner` and `shownTextCorner` convert between the stored corner of a text and the one on show. The stored one depends on the size of the text, so a new size needs a new corner (`keepTextCorners`).

Sizes are picked in points and stored in capture pixels, multiplied once by the capture's scale (`sizeFor`, `toPixels`). A shape's saved size is therefore never read against a scale, so older sidecars and builds draw it the same, and the remembered sizes mean what they meant on a 1x capture. The widths, text, badge, stamp and callout sizes, blur strength, the fixed part of a highlighter's thickness and the offset of a duplicate all follow the scale. The teeth of a zigzag or torn cut do not, since saved shapes depend on where they fall.

That scale is the capture's `scaleFactor` from `meta.json`. Captures too old to have one use the window's `devicePixelRatio` (`fallbackScale`). The Library is zoomed by the text size setting, which changes that ratio, so `library_annotations` hands over the window's real scale instead. The zoom label's 100% is the size the capture had on screen, not one image pixel per CSS pixel.

### The canvas

- The canvas is the smallest box around the capture and every `image` shape (`canvasBounds`). It is derived and never saved. Other shapes grow it only when the document has `fitCanvas: true`, which **Fit canvas** sets. Always ask `docCanvas`, not `canvasBounds`, how big the canvas is. It adds a margin (`fitMargin`) on the sides that annotations grow, and none on the others.
- `drawnBox` measures a shape as it is drawn, with its stroke, arrow head, pill, outline or shadow. Blurs and spotlights take no room, because they draw nothing past the capture. A crop wins over `fitCanvas`, so the button is greyed out while there is one. An older build ignores the field and exports without the extra room; saving there drops it and keeps every shape.
- Display space stays anchored on the capture, so the canvas may start at a negative `x` or `y`. Crop helpers take their `Bounds` from it, and `withCaptureBorders` adds the capture's own edges as snap lines once the canvas has grown.
- With `fitCanvas`, the **picture** is smaller than the canvas: it is the capture and the added images, held to the crop (`pictureIn`). The backdrop's corners and shadow belong to the picture. Without `fitCanvas` the two are the same.
- Without a backdrop, a thin outline marks a canvas that reaches past the capture, since clear room looks like the empty window. It is on the backdrop layer, which is never exported.
- Without a crop, the whole canvas is exported, and what nothing covers stays transparent.

## Rendering

The edits apply in a fixed order: cuts, annotations, crop, rotation and mirroring, backdrop, then `scale`.

- **The stage has four layers**: the backdrop, the content, the shape being drawn, and the handles with the crop outline. The shape being drawn has a layer of its own so that a move redraws that shape alone, not the capture and every other shape. `ShapeNode` is memoized for the same reason, so give it stable callbacks (`useStable`). Keep every function and list on the content layer's nodes stable too, `sceneFunc` and `clipFunc` above all: a new one is a change to Konva, and one change repaints the whole layer. The content layer draws the joined image, the captured pointer, the spotlight shade, then `doc.shapes`.
- **Copy, Pin and Export render the live content layer** (`flatten` calls `layer.toCanvas`). It puts the stage at 1:1 for the draw and back afterwards, all in one task, so nothing shows. Undoing the zoom with a pixel ratio of `1 / view.scale` leaves a rounding error, and the webview draws text on whole pixels, so a baseline halfway between two moved by a pixel with the window's size. Whatever is on that layer is exported, so put handles and guides on the last layer. The parts of shapes past the canvas are drawn faded by `Outside`, which is on the last layer for that reason: it draws the live nodes again, clipped to what the content layer leaves out. The callout guide line and the faded AI suggestions are on the content layer and are included in a Copy made while they show.
- The content layer is clipped to what will be exported, so nothing shows in the editor that Export would leave out. With Crop or Cut out picked it shows the whole canvas instead, with the crop's outside dimmed.
- The capture is drawn with hard pixels once one of its pixels covers two on screen (`CaptureNode`), and smoothed below that. This changes only the view.
- `render` first waits for `assetsReady` and `stampsReady`, which resolve only after React has committed the loaded images to the layer. A missing or unreadable image counts as finished and draws nothing.
- **The preview and the export draw the backdrop separately.** The preview uses Konva nodes and the export uses `composeBackdrop`. They agree because both use `backdropLayout`, `backdropPaint` and `blurredBackdrop`. Change those shared functions rather than one side.
- `BlurNode` applies its filter by caching the node in an effect, because Konva filters work only on a cached node. Before that effect runs the node shows unblurred pixels, so an off-screen render must wait for a frame and redraw before it flattens, as `renderCapture` does. A hidden window may never get a frame, so `renderCapture` goes on after 100 ms; the effect has run by then, because it is a layout effect and the render is flushed at once.
- Blur and Magnify read the joined image, not what is drawn on the stage. A blur draws nothing past the capture's edges, so it cannot hide part of an added image there, and a lens shows its spot unblurred even when a blur covers that spot.
- A blur must be solid, or the sharp pixels show through. `BlurNode` therefore grows its box to whole pixels inside the capture (`wholePixels`), and `blurFilters.ts` makes every pixel in it opaque, clear ones too. Keeping each pixel's own alpha would keep the shape of letters written on a clear background. So a blur over a jagged join or a rounded window corner fills it, as Solid does. Only an area with nothing in it at all stays clear.
- While a blur is drawn, and while a set of shapes is dragged or nudged, `ShapeNode` shows a stand-in from `rough.ts`, since filtering a large blur or dozens of them on every move takes most of the frame. The filter runs once, on release. **The stand-in is a cover too**: Copy, Pin and Export can be pressed with the mouse button still down, and they draw the content layer as it is, without ending the drag. So it draws the pattern of the finished blur (see [What a blur keeps](#what-a-blur-keeps)) from a tone read at a few thousand single pixels, never from averages, and where it finds nothing it draws grey rather than leave the picture bare. A blur being drawn is in the content layer as well, or a Copy would leave it out and show what it is being drawn over. The stand-in is swapped in a layout effect, before the browser paints, so no frame shows the text under it.
- `SpotlightDim` fills non-overlapping rectangles as one path, so the shade neither doubles up nor leaves seams. It covers the capture only. A blur is drawn above the shade, so `BlurNode` shades its own part again (`dim`).

### Backdrop

- `padding` is in capture pixels. `radius` is in points when `radiusUnit` is `"pt"` and in pixels in older sidecars.
- `fill` is a gradient or mesh ID, a hex colour, or one of `BACKDROP_FILLS`. An `image` fill stores an absolute path, and a file that has moved leaves the plain underlay showing.
- **Balance** shares the padding unevenly so the content inside the capture's plain border looks centred. `plainBorders` counts rows first and then measures columns only between them, so a title bar does not hide a side margin. Balance is off when the exported area reaches past the capture.
- **The shadow has three forms.** An opaque plate casts it for an ordinary capture. With zigzag or torn cuts, the image itself casts it, so the backdrop shows through the gaps. When the area reaches past the capture (`reachesPast`), a black silhouette with the content's own alpha casts it (`shadowPlate`). The silhouette is drawn out of sight with its shadow offset back (`shadowShift`); otherwise it would darken see-through pixels and give clear areas a shadow.
- **With `fitCanvas`, only pictures are rounded and cast a shadow.** The capture, the spotlight's shade, blurs and added images each sit in a group named `rounded`, clipped to the picture's corners in the editor and, for the export, by `withRounding`. Annotations are outside those groups, so the corners do not cut them. `composeBackdrop` gets the picture's place as `fitted`, and a silhouette is drawn from the pictures alone (`drawPictures`). Without `fitCanvas` the whole area is rounded and casts the shadow, as it was before the field existed.
- `shadowShift` must take the right-hand edge of what casts the shadow, not its width. With only the width, part of the silhouette showed beside a picture on a wide backdrop.
- The blurred fill samples only the capture's part of the area (`blurArea`). Where the webview has no canvas `filter`, it shrinks the image hard and stretches it back.

### Rendering without an editor

`renderCapture` draws a saved capture on a hidden stage for the Library's and hub's thumbnails, Copy and Pin, and for a guide's steps. A saved crop is held to the canvas, as in the editor. `renderPlan` works out what it needs.

- It rejects an unknown sidecar version, so Copy and Pin fail rather than give out the original, which matters when a blur hides something. Thumbnails fall back to the original.
- It loads stamp images before drawing. A stamp that takes over 5 s to load is left out.
- It draws the same things as the editor: added images, the grown canvas and the captured pointer. The caller hands over what is not in the sidecar through `CaptureParts`: how to read an added image, the captured pointer, and whether a pointer the edits never touched shows. An added image that cannot be read is left out.

### Export formats

- The page encodes JPEG itself and sends PNG for everything else. `editor::encode_export` re-encodes WebP, GIF, TIFF, BMP and PDF by the target's ending. `exportTarget` in `flatten.ts` and `export_encoding` in `editor.rs` must recognise the same endings, and both read the whole name, so a file named only `.pdf` is a PDF.
- JPEG, GIF, BMP and PDF have no transparency, so `onWhite` fills clear parts with white in the page first.
- TIFF is written by `tiff_with_alpha`, because the `image` crate leaves out the `ExtraSamples` tag and libtiff-based readers then show clear parts as black.
- A PDF is one page holding the lossless image at 96 pixels per inch.
- An export is written to a hidden file beside its target and renamed over it once it is whole (`whole_file.rs`), so a full disk leaves the file it was to replace as it was. Guides are exported the same way, and a Markdown guide renames nothing until its text and every picture are written.
- `check_export_target` refuses the original, its sidecars, and its assets folder.
- Images travel as raw request bodies, with the export path URI-encoded in the `x-export-path` header. Export dialogs share `chooseExportFile` in `src/app/exportDialog.ts`, which opens in the last export folder.
- `save_dialog.rs` opens the dialog, not the dialog plugin's own command. A name typed without an ending gets one after the system dialog has closed, so the system never asked about replacing that file; `choose` asks, and **Cancel** goes back to the dialog.
- On Linux it is Grab-it's own `GtkFileChooserNative`, because the plugin never says which format was picked and GTK leaves the name alone when it changes. The native chooser never signals that change either, so it is checked every 50 ms while the dialog is open. The dialog is modal, and GTK blocks a whole window group for that, so the calling window gets a group of its own meanwhile. Other editors, pins and captures keep working. macOS has no format list, so there the ending decides.
- WebP holds at most 16,384 pixels a side, so `check_webp_size` refuses longer images by name before the encoder fails.
- `editor_export` is async. On the main thread, a slow format such as GIF froze every window.

## Tools

### Pointer and keyboard

- The text box opens on mouse up, because the default action of mouse down would blur it straight away. `Enter` and the blur it causes both commit, so `committedDraft` guards against saving the same text twice.
- The text box shows the draft in the shape's own font, size, colour and style at the view's scale, and the shape being edited is hidden meanwhile, so nothing jumps on `Enter`. `draftStyle` must follow what `ShapeNode` draws.
- Hit bands are 12 to 17 screen pixels wide at any zoom (`hitBandAt`). The band changes in steps, because each new value renders every shape again.
- Spotlights and unfilled rectangles and ellipses are hit on their edge only, so what is inside stays free to draw on. With a tool that draws by dragging, a press on the edge of one that is not selected, or on a line or arrow, draws too (`edgePress`), and a release within `CALLOUT_CLICK_PX` picks that shape instead. With Select, `ShapeInside` takes clicks and drags inside the unfilled ones, and inside a spotlight once it is picked. These insides lie under every shape and under the pointer, so whatever else is there comes first, and the smallest lies on top (`insides`).
- Every selection is a list of ids. `selection.ts` applies a change to all of them and returns the same document when nothing changed, so a set takes one undo step. Handles show for a single shape only; a set shows outlines. On a shape that is small on screen the handles stand off by `handleGap`, or they would cover it and every drag would resize it.
- A mouse wheel zooms and a trackpad's two-finger scroll pans; a pinch arrives as a wheel event with `ctrlKey`. The webview does not say which device it was, so `wheelGesture` judges the first event by its size (a mouse turns in whole notches of 120) and keeps that answer until the wheel rests for 250 ms.
- Konva leaves a dragged node under the pointer, and react-konva reapplies `x` and `y` only when they change. Code that snaps a drag must set the node's position itself, as `LineHandles` and `placeCropBox` do. `takeTransform` resets scale, and position for point shapes, for the same reason.
- For a handle pulled past the opposite side Konva turns the node by 180°. `takeTransform` reads that back for shapes that may turn over (`turnsOver`). The others always stand upright, so the transformer does not flip them.
- The drawing tools can also select and move shapes. Drags with `⌘`/`Ctrl` or `⌥`/`Alt` draw a rectangle or an arrow instead, so `suppressDrag` turns the node's own drag off until mouse up. With Crop and Cut out, `⌥`/`Alt` turns snapping off.
- Konva hears the mouse only over the stage. While something is drawn, listeners on `window` follow the pointer and finish the drag when it is let go outside the canvas.
- Sliders, colour pickers and checkboxes keep the focus after a click, so they do not count as typing (`isControl`). Shortcuts work while one is focused, except the plain arrows, `Space` and `Enter` it uses itself. `Space` also presses a button reached with `Tab`; after a click with the mouse it pans, though the button may still have the focus.
- A tool key held past `HOLD_MS`, or held while something is drawn, restores the previous tool on release. Losing window focus ends the hold, because the key-up never arrives.
- Control-click on macOS also reports a context menu, so the tool wheel ignores one with `ctrlKey`.
- `Alt+Left`, `Alt+Right` and `Ctrl+D` call `preventDefault` even when they have nothing to do, since the webview would otherwise navigate or bookmark. The exception is `⌥` with an arrow while typing on macOS, which moves the cursor by a word.
- Drawing, picking and cropping with the keyboard works only while the canvas has the focus and `canvasKeys` allows it. `Tab` turns it on. A tool's key moves the focus to the canvas and makes it ready, and the first `Enter` turns it on. A press of the mouse turns it off, so someone who uses the mouse keeps the arrows, and `⌥`/`Alt` with the arrows, for stepping through captures.
- `Alt` with the arrows resizes as part of a run of nudges, so it is one undo step and a blur is measured again when the run ends.
- The focus ring of the canvas is an `::after`, because Konva's canvases cover an outline.
- File drops report physical pixels, which are divided by `devicePixelRatio`.

### Snapping, highlighting and cutting out

- `edges.ts` finds lines on a greyscale copy at most 512 px on its long side. `EditorWindow` runs it once per image when Crop or Cut out is first picked, during render rather than in an effect, so the first drag already snaps.
- A nearly level highlighter stroke is fitted to the line of text under it (`imageTextBand`). A run of rows that reaches the top or bottom of the searched area is a picture or a block of text, and one under `BAND_MIN_HEIGHT` is a rule; neither counts. Without text the stroke is straightened (`straightenPath`).
- A strip that holds the whole crop is refused (`takesWholeCrop`). Without a crop left, the picture would show what the crop hid.
- `cutAnnotations` moves shapes past the strip, shortens those that cross it and removes those wholly inside. Text, callouts and stamps stand upright on a turned capture, so their boxes are measured as they show. An added image is not made of capture pixels, so it only moves. `restoreStrips` puts the pixels back but not removed or shortened shapes.
- Zigzag and torn teeth are cut out of the parts that are kept, never out of the strip: `cutAnnotations` has already dropped any blur that hid it. `cutShift` stays the same, since saved shapes depend on it, so the gap drawn is `CUT_GAP` plus `CUT_DEPTH`.
- A torn edge is drawn from its saved `seed`, so it looks the same in the preview, the export and later sessions.
- `validCuts` leaves out cuts that do not fit the image. The editor and `renderCapture` must both use it, or shapes land in different places.

### The top bar

- The bar is always one row of a fixed height, so the canvas never moves when the tool changes. The options for the tool have a slot of their own at the left, and everything after it stays put.
- `barLayout` decides by the window's width what is in the bar, what is under **More**, and which buttons keep their labels. Within the slot, `useFold` measures the options and folds the colours, the longer options, or both, into a button each. It takes the first of `FOLDS` that fits, so a tool with long options, such as Magnify, folds those and keeps its colours.
- `usePanelPlace` moves a panel left until it fits in the window and limits its height. The video editor docks the Backdrop panel at the side, so it passes `docked` to leave the panel where the layout puts it.

### Added images

- Dropped and pasted images are copied into `<name>.assets/` under a new `<stem>-<millis>.<ext>` name, opened with `create_new`, so they outlive the original and two saves never share a file. Only PNG, JPEG, WebP and GIF files up to 64 MB are read.
- `read_asset` accepts only a plain name that still resolves inside the folder once links are followed, so the page cannot read any other file.
- An image added to a turned or mirrored capture carries the opposite `rotation`, `flipX` and `flipY`, so it comes in upright. It is placed in display space, so "beside" means as the capture shows.
- Removing an image from the document keeps its file, as Undo may need it. The folder goes when the capture is deleted.

### Stamps and arrows

- Stamps are stored by `name`: an icon, a `cursor-*` pointer, `keycap`, or `emoji-<codepoint>` after Noto's `emoji_u<codepoint>.svg`. A name must never change once shipped, because a sidecar with a name this build lacks loses the stamp.
- The emoji SVGs are unchanged files from [Noto Emoji](https://github.com/googlefonts/noto-emoji) under the Apache License 2.0. Keep the `LICENSE` in `src/editor/stamps/` with them. The pointer SVGs are Grab-it's own.
- `arrowGeometry` gives the same path data to the picker's previews and to `ShapeNode`, so an arrow style is changed in one place.

### The captured pointer

`meta.json` keeps the mouse pointer apart from the pixels; see [capture](capture.md). The sidecar's `pointer` (`shown`, `x`, `y`, `scale`, `look`) is written only once the user changes it. Until then `pointerState` takes the captured place, moves it through the cuts, and shows it when **Show the pointer in new captures** is on. `x`, `y` is the hot spot, so a different `look` points at the same place. A cut that removes the hot spot hides the pointer, and restoring strips does not show an edited pointer again. Dragging and nudging keep half of the pointer on the canvas (`pointerInside`), since it cannot be found again once it is out of the picture. One that was captured nearer the edge than that is not moved in.

## Blur private details

- `findDetails` matches emails, phone numbers, Luhn-checked card numbers and street addresses against the capture's OCR word boxes. `editor_words` returns the boxes the Library stored, or reads them now (see [library](library.md)). Clicking a word with the Blur tool uses the same boxes to blur it everywhere.
- The boxes must belong to the picture on show. `editor_image` therefore notes what it sent, and `editor_words`, `editor_faces` and `editor_annotate` refuse once the file holds something else (`check_still_shown`, after reading, so a change while it reads counts too). Boxes the Library stored for an older version of the file are not used (`has_old_contents`).
- Matching runs over words joined with spaces, and lines joined with newlines, then maps back to one rectangle per line. Each kind is looked for in what the ones before it left: emails, then dates and times, which are nothing private, then cards, then phone numbers. A card is tried at every group of digits in a run, since a quantity, expiry date or security code often stands beside it; inside a longer run its groups must have at least 4 digits, except the last, so that a row of small numbers rarely passes for one. Street suffixes that are also button labels, such as "Close" and "Row", are left out so that "Step 2 Click Close" is not an address.
- Vision often returns one number in a monospace font as several lines side by side. `joinFragments` puts them together first, by the same rule as `should_merge_fragments` for copied text.
- Text engines misread the `@` of small monospace text as `?`, `©`, `0` or `G`, put a space beside it or beside a dot, or lose it. `MISREAD_AT` takes those for an email only when the word ends in a common domain ending and is not part of a web address; `G` and `0` need more, since `TheGuardian.com` is no address. An email with no `@` at all is found only when the page shows another at the same domain.
- A street number may be a range or have a comma after it, and a name may hold small words such as `van` or `de`. Those forms also turn up in ordinary text, so in them a date before the comma ("In 2024, Wall Street") or a name such as "Google Drive" is no address. A match that runs over more than two lines is looked at again in its first two.
- **Text can be one very long word**, such as a key or encoded data. Trying the `EMAIL` pattern at every letter of it takes time by the square of its length, so `spansAroundAt` looks for each `@` and tries only where the address before it can start. The tests compare the processor time of a short and a long text instead of setting a time limit, which a busy computer would miss.
- A run of digits that is too long for one phone number is searched again for the shapes of `PHONE_IN_RUN`, so that an order number or a second phone column beside it does not hide it.
- A match that reads as a sum of money, such as `R 12 450.00`, is not a phone number (`isAmount`). A currency sign that is followed by digits belongs to those: in `5551234567 $45.00` the first number is a phone number.
- Results become ordinary `blur` shapes in one undo step, each grown by `coverMargin`. OCR boxes are tight and are read from a smaller copy of a large capture, so on a 5K one they miss the tops of the letters by several pixels, and the margin has to grow with the text. Turning the button off removes only the blurs it added.
- Text and faces are looked for separately. When one of them fails, what the other found is still blurred, and `privateReport` names what was not checked. That message stays longer than others (`WARNING_MS`), with the reason in its tooltip.
- Everything runs on the computer. Keep it that way.

### What a blur keeps

**Pixelate and Smooth are not made from the pixels they cover.** Real averages can be undone: whoever knows the font and size draws each possible digit, blurs it the same way and compares. That read 16-digit numbers back from both styles at the strengths the app picks. `blurFilters.ts` takes one colour from the whole box, the middle value of each channel rounded to `TONE_STEP`, and shades it with a fixed pattern of blocks or soft clouds.

- The pattern comes only from the blur's place and strength, so the window, Copy, every export, thumbnails and guides agree, and two blurs of one size do not look alike. Nothing of the content may go into it, not even as a seed: a list of guesses could be checked against that.
- On a plain background the middle value is the background, whatever the text says. Over a gradient, or under letters so heavy that they fill about half the box, it can move by a step, which tells a few pictures apart but no characters.
- The layout of a photo under a blur is lost too, because nothing tells a photo from a photo of text.
- It happens when the blur is drawn, so blurs in existing sidecars are safe as well. They keep their place, style, tone and block size; only the pattern is new.

### Strength

Strength sets the size of the blocks or clouds, and hides nothing by itself. `coverStrength` gives a blur at least a share of the text's height (`COVER_SHARE`), and never less than the strength picked. This keeps the look in proportion to the text, and hides large text in an older build, which still averages the real pixels.

- The height of a detail or a clicked word comes from its OCR box with the margin added, since the box alone is tighter than the letters. For a blur drawn by hand, `imageTextHeight` looks for the tallest line of text under it.
- `coverChanged` does the same for a blur dragged, nudged or stretched over larger text, or switched to another style. A run of nudges is compared with where it began, in `endNudges`, since a step of one pixel tells too little. One that stays on the same text keeps the strength the user gave it.
- Faces have no text height, so theirs goes by the shorter side of the face (`FACE_SHARE`).
- Solid keeps a `pixelSize` that hides the text, because an older build draws it pixelated.
- The strength is saved per shape, so a blur keeps its block size.

### Faces

Faces come from `faces.rs`, which runs the [UltraFace](https://github.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB) RFB-320 model (MIT) with rten, loaded on first use:

- rten cannot load the published opset 9 file, so the bundled copy in `src-tauri/face-models/` is converted to opset 11 and simplified. The script is in `LICENSE.md` there.
- rten 0.24 panics on the model's own box decoding, so `faces.rs` reads the raw offsets (node `460`) and decodes them against the model's prior boxes. `priors` must keep the order of the model's outputs.
- The model sees 320 × 240 px, so a face in a large capture would shrink to nothing. `detect` looks at the whole picture, unless that would squeeze it to less than half its shape, and then at overlapping windows of it at halving scales. The finest is full size for a capture of at most 2048 px a side and half size for a larger one, where text and faces are usually drawn at 2×. It finds most faces about 15 px wide and nearly all from 20 px.
- There are 70 such windows in a 1080p or 4K capture and 590 in one of 2000 × 40,000 px, at about 5 ms of one core each. Up to eight threads (`MAX_CREW`) share them, each with a one-thread rten pool, since one small window gains little from more. Windows of one colour are skipped (`is_plain`). On an M-series Mac that takes 0.06 s for 1080p and 0.7 s for 2000 × 40,000 px.
- A box that touches the edge of a window is left to the next window or scale, which sees the face whole. A box inside a larger one is dropped, and so is one much wider than high, which is text.
- An enlarged photo can get a false face from the finest scales. Keeping a large box only when the next coarser scale finds it too removes a third to half of those, but loses a few partly covered faces, so it is not done.
- To replace the model, update its SHA-256 in `faces::tests::MODEL_SHA256` and in `LICENSE.md`, and check the node name.
- `GRAB_IT_FACE_MODELS` loads the model from another directory. The bundled one is listed under `bundle.resources` in `tauri.conf.json`.

## AI suggestions

The request and the provider are covered in [AI](ai.md). In the editor:

- **Annotate with AI** is offered while `ai.enabled` is on. Whether captures are described is another setting, so `aiStatus` must not decide it. `set_preferences` emits `SETTINGS_CHANGED_EVENT` when AI is turned on or off, for editors that are already open.
- `⌘`/`Ctrl` with `Enter` in the request field stops there, because the window takes those keys to copy and close wherever the focus is.
- Suggestions stay in original pixels and outside the document. They pass through the current cuts and tool styles on every draw and again on **Apply**, so a cut made or undone during the preview moves them too.
- **Apply** adds them all in one undo step, and they are ordinary shapes from then on.
- **Cancel** only increases `aiRequest`, so a late answer is ignored. The call itself runs on.

## Preferences

The editor's choices are the `editor` section of `settings.json`; see [settings](settings.md).

- `fromPreferences` checks each value separately and falls back to the default. It never restores Crop or Cut out as the tool, because both hide the backdrop. Nothing is saved until loading succeeds, so unreadable preferences are not replaced with defaults.
- Arrow style, lens options, crop ratio and cut style last for the session only.
- Several editors can be open, and each keeps the choices it opened with. `set_editor_preferences` therefore takes the choices before and after, and stores only what changed between them, each width by itself. The look of a text is one choice in two fields.
- Backdrop presets and favourite colours have their own commands, and `set_editor_preferences` keeps the stored ones. Each change is applied again to the list as stored at that moment, one after another (`presetsQueue`, `favoritesQueue`). Do not save a window's own copy.
- A preset with an image fill keeps its own copy of the file in `backdrop-presets/` in the app data directory. These copies are never deleted, because captures framed with a deleted preset still use them.

## Shared with other windows

Changing these affects more than the image editor:

- The [video editor](video-editor.md) uses `BackdropPanel`, `backdropLayout`, `backdropPaint`, `paintBackdrop`, `parseBackdrop`, the backdrop presets, `history.ts`, the icons and `editor.css`.
- The Guide window uses `parseAnnotations` and `renderCapture`.
- The Library and hub use `renderCapture`, `copyImage` and `pinImage`. Pinned windows use `nudgeDelta`.
- The eyedropper borrows `Loupe` and `toHex` from `src/overlay/`.
- `recording_editor.rs` uses `editor::percent_decode`, `annotate.rs` uses `EditorState` and `capture_lines`, and `steps.rs` writes guide captures' sidecars with `write_annotations`.
