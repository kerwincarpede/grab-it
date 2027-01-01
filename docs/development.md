# Developing Grab-it

Grab-it is a [Tauri 2](https://tauri.app/) app with a Rust backend and a React + TypeScript frontend. This page covers setup, running, checks, tests, benchmarks and CI. To use Grab-it, see the [guide](https://kerwincarpede.github.io/grab-it/).

## Where to look

| Path | Contents |
| --- | --- |
| `src/grab-it/src/` | Frontend: React, TypeScript, Vite |
| `src/grab-it/src-tauri/` | Backend: Rust |
| `src/grab-it/e2e/` | Smoke tests that drive the built app |
| `src/grab-it-docs/` | The docs site and landing page: [docs site](architecture/docs-site.md) |
| `.github/` | Workflows, and the release scripts with their tests |
| `docs/assets/` | The README animation and the scripts that generate it and the landing page's |

The root `package.json` is an npm workspace over `src/*` with the one lockfile.

How each part works:

| Document | Covers |
| --- | --- |
| [Capture](architecture/capture.md) | Tray, hub, overlay, scrolling and step capture, Quick Access, pins, clipboard, files on disk, Wayland |
| [Image editor](architecture/image-editor.md) | Annotations, rendering and export, Blur private details |
| [Recording](architecture/recording.md) | Frame grabbing, sound, webcam, clicks and keys, finding ffmpeg |
| [Video editor](architecture/video-editor.md) | Playback, clips, tracks, zooms, captions, export |
| [Library](architecture/library.md) | The database, search, OCR, QR codes and barcodes, clean-up |
| [AI](architecture/ai.md) | Providers, descriptions, tidied text, annotation suggestions, the agent command line |
| [Settings](architecture/settings.md) | `settings.json`, hotkeys, permissions, first run |
| [Releases](releases.md) | Versions, promotion, updates, signing, ffmpeg builds |

## Setup

1. Install [Node.js 22](https://nodejs.org/) and stable Rust through [rustup](https://rustup.rs/), then `rustup component add rustfmt clippy`.
2. Install Tauri's [system dependencies](https://tauri.app/start/prerequisites/). On Debian and Ubuntu, this is everything Grab-it needs:

   ```sh
   sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
     librsvg2-dev libxdo-dev libssl-dev patchelf build-essential curl wget file \
     libx11-dev libxtst-dev libxi-dev libasound2-dev pkg-config libclang-dev \
     libxcb1-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev \
     libwayland-dev libegl-dev libgbm-dev
   ```

   The PipeWire headers must be 1.0 or newer, so Ubuntu 22.04 is too old.
3. Run `npm ci` at the repository root.

## Run

```sh
cd src/grab-it
npm run tauri dev
```

Grab-it starts in the tray with no window. To open a window or start a capture directly, pass `--open` with `settings`, `library`, `welcome`, `region`, `all-in-one`, `scroll`, `repeat`, `text`, `colour`, `record`, `steps`, `editor <file>`, `quick <file>`, `pin <file>` or `guide <file>`. npm, the Tauri CLI and cargo each take one `--`, so three are needed:

```sh
npm run tauri dev -- -- -- --open settings
src-tauri/target/release/grab-it --open settings   # a built binary
```

Only one Grab-it runs at a time. A second launch hands its arguments to the first.

The agent command line (`shot`, `record`, `windows` and others) talks to a running copy with **Settings → AI integration → Let AI agents use Grab-it** on, for example `src-tauri/target/debug/grab-it windows`. See [AI](architecture/ai.md).

On a Mac, `./dev-install.sh` builds this checkout as **Grab-it Dev** and installs it beside the released app. It has its own bundle identifier, so its settings and Library are separate, and it is signed with the same identity each time, so macOS keeps its permissions.

## Checks

The commands are in [AGENTS.md](../AGENTS.md#checks), and CI runs the same ones.

- `npm run build` must run before the first Rust build, which embeds `dist/`.
- The coverage floors for the frontend are in `vitest.config.ts` and the Rust one is in `ci.yml`. Rust counts lines only, because branch coverage needs nightly. For the Rust report, install [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and the `llvm-tools-preview` component, then run `cargo llvm-cov --manifest-path src-tauri/Cargo.toml --html`.
- No test in a plain `cargo test` needs a network, a display or user data, except `pinned_builds_are_still_published`. The tests that need ffmpeg with libx264 or an X11 display are ignored there and run in the Checks job, each X11 test on an Xvfb of its own. That Xvfb runs with `-noreset`, because it otherwise restarts when a test closes its only connection, and the next connection fails. The IPC tests (`src-tauri/src/ipc_tests.rs`) call the real commands on Tauri's mock runtime with temporary files. That runtime panics when it is asked for the primary monitor, so `show_editor` does not ask in a test build.
- The OCR fixture `ocr-pineapple.png` is a 640×160 image reading "Order pineapple today", made with ImageMagick.
- OCR, code reading and image crates are optimised in dev builds too (`Cargo.toml`), because they are unusably slow otherwise.
- The jsdom tests turn off React's owner stacks and the canvas context (`src/test/setup.ts`). React records a stack for every element it creates in development, and jsdom only logs an error for a canvas; both slow every render.
- `.gitattributes` keeps LF line endings in the agent skill, which is embedded byte for byte, and in the noise model, whose checksum is pinned.
- `npm run tauri build` makes installers in `src-tauri/target/release/bundle/`.

### Generated bindings

`src/app/bindings.ts` holds the types of the commands, generated from Rust by [tauri-specta](https://github.com/specta-rs/tauri-specta). After changing a command's signature, or a type it sends or receives, run this from `src/grab-it/` and commit the result:

```sh
npm run bindings
```

`cargo test` fails while the file is out of date. Byte commands (`byte_commands!` in `lib.rs`) are not in it, and their callers and mocks type them by hand. `specta` and `tauri-specta` are release candidates pinned to versions that work together, so update both at once.

## Smoke tests

`src/grab-it/e2e/` drives the built app with WebdriverIO through [tauri-driver](https://v2.tauri.app/develop/tests/webdriver/), on Linux under X11 and on Windows. Each spec file starts a fresh Grab-it and checks the files it leaves on disk. Wayland and macOS are checked by hand.

```sh
sudo apt-get install -y webkit2gtk-driver xvfb xauth xdotool dbus
cargo install tauri-driver --locked
cd src/grab-it
npm run e2e        # builds the e2e binary, then runs every spec
npm run e2e:run    # runs the specs against the last e2e build
```

- The build uses the `e2e` Cargo feature, in which `GRAB_IT_E2E_CAPTURE` names a PNG that replaces every monitor and window capture. Release builds never turn it on.
- Each run keeps its logs, captures and failure screenshots in the folder it prints, or in `GRAB_IT_E2E_RUN`.
- On Linux the suite starts its own Xvfb, a private session bus so that a Grab-it you have open is left alone, and a throwaway home. `GRAB_IT_E2E_DISPLAY=inherit` uses your display instead, to watch.
- **On Windows the suite deletes Grab-it's real settings and Library**, because Tauri asks Windows for those folders and they cannot be redirected. It runs only when `CI=true` or `GRAB_IT_E2E_REPLACE_APP_DATA=1`.
- Windows also needs an msedgedriver that matches the installed WebView2 runtime, named in `MSEDGEDRIVER` or on `PATH`.

When writing specs:

- `recording.ts` starts with `fixtures/recording.mp4` in its Library.
- Find windows by route and content (`switchToPage`), never by the order of handles.
- Read text from the DOM (`waitForText`, `markByText`). WebKitWebDriver does not answer Get Element Text reliably.
- Use `clickHidingElement` for a button that hides its own window. A WebDriver click there waits for a redraw that never comes.
- The seeded settings keep text at 100%. At another size WebKitWebDriver clicks in the wrong place.
- Place drags and pixel checks from the screen size the spec reads, so that it passes at any resolution.
- The hub opens only from a tray click, which WebDriver cannot make. The Library's New capture menu runs the same `hub_capture` command.

### macOS checklist

Check a macOS build by hand, with a new save folder:

1. Quit Grab-it and open it. The menu bar icon appears, and the first launch opens the welcome.
2. Click the icon, press **Region** and drag a box. A PNG and its `.meta.json` appear in `originals/`, and Quick Access shows the capture.
3. Capture the whole screen from the hub. The PNG is the display's size in pixels.
4. Click **Annotate**, draw a rectangle and close the editor. `.annotations.json` holds a `rect` shape.
5. Open it again and **Export…** a PNG. The file is written and the original is unchanged.
6. Delete a capture in the Library. Its PNG and sidecars are gone from `originals/`.
7. Turn off **Settings → After a capture → Copy every capture to the clipboard**, quit and reopen. It is still off.

## Benchmarks

Run these from `src/grab-it/` after `npm run build`:

```sh
cargo bench --manifest-path src-tauri/Cargo.toml --features bench                    # every Rust bench
cargo bench --manifest-path src-tauri/Cargo.toml --features bench --bench library    # one file
npm run bench                                                                        # every frontend bench
npm run bench -- overlay/geometry                                                    # one file
```

- The Rust benches in `src-tauri/benches/` reach the app through the `bench` module in `lib.rs`, which only the `bench` feature builds. The `bench` profile skips link-time optimisation, so its times compare commits rather than measure the shipped app.
- Live X11 benches in `x11_shm` run only with a display. Benches that encode are skipped without an ffmpeg; `GRAB_IT_BENCH_FFMPEG` names one for `capture`.
- Frontend benches sit beside their modules as `*.bench.ts`. jsdom has no canvas, so they time layout and pixel maths, not drawing.
- After adding a bench or changing what one imports, update the path list in `bench.yml`. Never name a bench `new`, `base` or `change`: criterion uses those folder names itself, and `bench.yml` finds results by them.

To compare a Rust change with `main`, add `-- --save-baseline main` on `main` and `-- --baseline main` on the branch. For the frontend, write a JSON report on each side and compare them from the repository root:

```sh
npm run bench -- --reporter=default --reporter=json --outputFile.json=/tmp/head.json
python3 .github/scripts/bench_report.py --vitest /tmp/head.json --vitest-base /tmp/main.json
```

The capture overlay has its own bench in the running app: see [capture overlay performance](analysis/capture-overlay-performance.md).

## CI

| Workflow | Runs |
| --- | --- |
| `ci.yml` | On every pull request. One that changes more than docs gets checks and coverage on Ubuntu 24.04, Rust tests on Windows and macOS, smoke tests on Linux and Windows, and native builds. One that changes the docs site gets a build of it, and one that changes the installer gets `install.yml` |
| `release.yml` | On pushes to `main` that change more than docs; it calls `ci.yml`. See [releases](releases.md) |
| `bench.yml` | Benchmarks on pull requests that touch benched code, and a stored baseline for each push to `main` |
| `docs.yml` | Publishes the docs site from `main` |
| `install.yml` | Tests the one-line installer; `ci.yml` calls it |

- `ci_route.sh` chooses the jobs from the files a pull request changes. The workflow itself has no path filter, because a workflow that never starts also never reports, and a pull request would wait for it for ever.
- **Required checks** is the one job to require before a merge. It always runs, and passes only when every other job passed or was not needed. A new job in `ci.yml` must be in its `needs`, which `test_ci_route.py` checks. It must keep `if: always()`: GitHub counts a skipped check as passed. Runs that are not for a pull request call it **All checks**, so that a manual run, which has no smoke tests, cannot stand in for it.
- Installers are built only when packaging inputs change, for releases, or when asked for through **Actions → CI → Run workflow**. Other pull requests link the app without bundling it.
- `build.rs` embeds `windows-app-manifest.xml` through the linker. Tauri's own manifest covers only the app, and without it the Windows test executables fail to start.
- The Rust cache key names the build targets. A cache with an unchanged key is never saved again, so without them the universal macOS build would keep restoring a single-architecture cache.
- `install_linux_deps.py` downloads all packages before installing any, with time limits and a second mirror, so that a timeout never interrupts dpkg.
- Benchmark reports flag slowdowns over 10% without failing. The base and head ran on different machines, so treat them as leads. To time both on one runner: `gh workflow run bench.yml --ref my-branch -f base=<sha>`.
