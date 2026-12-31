# Capture overlay performance on macOS

What limits the region overlay's speed, which changes are worth making, and how to measure one. How the overlay works is in [capture](../architecture/capture.md#the-overlay).

All figures are from one Apple M5 Pro (macOS 27, built-in display at 120 Hz, 4112 × 2658 px frozen image) with Reduce Motion on. Only synthetic events were used: nobody has yet confirmed the result by hand on a trackpad.

## Findings

- **WebKit draws web views at 60 fps by default, even on a 120 Hz display.** `overlay::render_at_display_rate` turns that off, which took dragging from 60 to 120 fps. Every private selector it uses is checked first.
- **A transition of any length on a piece that follows the pointer paints it a frame late.** An element with no `transition-property` transitions every property, so a reduced-motion rule of `transition-duration: 0.01ms` made the selection trail the pointer in nearly every frame. The rule is `transition: none`.
- **Moving pieces must be small and placed only with `transform`.** Resizing one large border, or changing a full-screen `clip-path`, repaints a layer the size of the selection on each move.
- **Pointer moves are rendered before the event returns** (`flushSync`). Otherwise React renders in a later task, and 50 to 60 of 300 hover frames show the old position.
- **The page's own work does not limit the frame rate.** Script takes under 1 ms a move. Switching off the loupe, the tint, the guide lines, their blend mode or the selection, one at a time, gained no frames. The loupe is about half of the GPU process's paint work, which costs power rather than frames.
- **Painting happens in WebKit's GPU process**, so main-thread timings do not include it.
- **The frozen image goes to the page as a BMP on macOS**, because WebKit needs about 100 ms to decode a PNG of this size. `encode_bmp` writes a 40-byte `BITMAPINFOHEADER` with `BI_RGB`, which ImageIO decodes in 6 to 7 ms. A V5 header with bit fields takes 21 to 26 ms, and ImageIO refuses a V4 header.
- **BMP is slower than PNG on WebKitGTK**, because the 8 MB of a 1920 × 1080 image take longer to reach the page than they save in decoding. On a busy eight-core Linux machine with software drawing, the image reached the page after 108 to 275 ms as a BMP and 15 to 64 ms as a PNG, and was painted after 237 to 557 ms against 142 to 293 ms (four or more openings each, taken in turns). Linux therefore keeps PNG.
- **WindowServer is the largest remaining cost**, at about a third of a core while the overlay is see-through. The page therefore calls `overlay_opaque` two frames after its image is painted, which saved 15 to 20%.

## Open opportunities

1. **BMP on Windows.** Measure decoding and transfer in WebView2 before changing `encode_for_page`.
2. **Loupe paint cost.** `getImageData` on each move is a synchronous round trip to the GPU process. Reading the colour from the BMP bytes instead was tried and changed neither CPU nor script time, so look at the readout text and the panel first.
3. **Check by hand** on a trackpad, with Reduce Motion both on and off, and with a Timelines recording in Safari's Web Inspector. Synthetic events skip WebKit's native event path.

## Measuring

Build a copy with its own identifier, so that the bench never shares settings or hotkeys with the released app. From the repository root, on a Mac:

```sh
cd src/grab-it && npm run tauri build -- --no-bundle \
  --config '{"productName":"Grab-it Dev","identifier":"com.kerwincarpede.grabit.dev"}'
cd ../..
docs/analysis/capture-overlay-bench/run.sh base "" 3          # label, switches, runs
docs/analysis/capture-overlay-bench/run.sh noloupe noloupe 3
docs/analysis/capture-overlay-bench/presented.sh "" 2         # switches, runs: frames on screen
```

Quit every running Grab-it first, including Grab-it Dev. A running copy with the same identifier would take the bench's `--open region` and leave an overlay on the screen, so the scripts refuse to start. Logs go to `BENCH_OUT`, or `grab-it-bench` in the temporary folder, and `GRAB_IT_BIN` names another binary. The bench cancels each capture, so it adds nothing to the Library.

`GRAB_IT_OVERLAY_BENCH` turns the bench on in any build, even when empty. Each overlay then replays a 2.5 s hover sweep and a 3 s drag at 120 Hz once its image is painted, prints its figures to stderr and cancels. The harness is `src/overlay/bench.ts` and the `overlay_bench_*` commands in `overlay.rs`.

The variable's value is a comma-separated list of switches:

| Switch | Effect |
| --- | --- |
| `noloupe`, `nodim`, `noguides`, `noselection`, `noimage`, `nohint` | Hide one piece |
| `nolensdraw` | Show the loupe without redrawing its canvas |
| `noblend`, `nowillchange` | Drop the guide lines' blend mode, or the `will-change` hints |
| `leak` | Bring back the 0.01 ms transitions |
| `lazy` | Render moves in React's own time, without `flushSync` |
| `raw` | Dispatch the bench's moves without flushing them |
| `probe` | Count the frames in which a piece is painted away from the pointer |
| `cap60`, `png`, `noopaque` | macOS: keep the 60 fps limit, send a PNG, or stay see-through |

### Reading the figures

- `BENCH` lines give `fps`, frame intervals, `missed` (frames over 12.5 ms), `scriptPerMove`, `renderPerFrame` (style and layout, not paint) and the marks of opening. `BENCHCPU` lines give the CPU seconds of WindowServer, WebKit's GPU process and the app.
- Trust `probe` for lag. `presented.swift` counts commits, not pictures: a late piece still counts as a new frame, so compare only builds with the same transitions.
- WebKit rounds `performance.now()` to 1 ms, so script times mean something only as averages.
- WindowServer's CPU covers the whole machine, which used about 0.2 s per 7.5 s run when idle. Totals of WebContent processes are unreliable, because they come and go with the overlay windows.
- A bench command that blocks the main thread shows up as a hitch, so `overlay_bench_log` is asynchronous.
- `presented.swift` records the overlay's window rather than the display. Anything moving beneath a see-through overlay would count as a new display frame.
- `GRAB_IT_TRACE_OVERLAY=1` prints the backend's steps in opening the overlay.
