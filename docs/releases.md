# Releases, updates and ffmpeg builds

How a merge becomes an Edge release, how the owner promotes one to Stable, how installed copies update, how the macOS app is signed, and where ffmpeg comes from.

## Files

| Path | Owns |
| --- | --- |
| [`release.yml`](../.github/workflows/release.yml) | Edge releases: reserves the version, calls `ci.yml`, publishes |
| [`promote.yml`](../.github/workflows/promote.yml) | Makes an Edge release Stable |
| [`ci.yml`](../.github/workflows/ci.yml) | The checks and installer builds that both pull requests and releases use |
| [`install.yml`](../.github/workflows/install.yml) | Tests the one-line installer (`src/grab-it-docs/public/install.sh`) against the latest Stable release |
| `.github/scripts/release_version.py`, `release_titles.py`, `promote.py` | Choosing the version, the title and the release to promote |
| `.github/scripts/updater_manifest.py`, `check_manifest.py`, `homebrew_cask.py` | `latest.json` and the Homebrew cask |
| `src/grab-it/src-tauri/src/update.rs` | Checking for and installing updates in the app |
| `src/grab-it/src-tauri/src/ffmpeg.rs` | The pinned ffmpeg builds |

## Edge releases

- Every push to `main` that changes more than docs (the site, `docs/`, or Markdown outside `src-tauri/`, as the app has `SKILL.md` built in) becomes a GitHub pre-release, never marked as the latest. Only copies on the Edge channel offer it. This run is also `main`'s CI, so each merge is built once and those installers are the release.
- The version job reserves a version by opening a draft, and is the only serial step. Two installer pipelines can then run at once. Every code merge keeps its release, even when a later one finishes first.
- The tag is created only when the draft is published, after every check and build has passed. A failed run leaves its draft, so its version stays reserved, and retrying the same commit reuses it.
- Once a later version is out, unfinished drafts for lower versions are deleted after a day. Retrying such a commit reserves its version again.
- GitHub now and then refuses a call it accepts moments later, so opening the draft, adding `latest.json` and publishing are each tried three times. **Re-run failed jobs** can finish a release whose publish job failed: `publish_release.sh` replaces a `latest.json` that an earlier try left, and leaves a release that is already out alone.
- Release notes come from GitHub's **What's Changed** list without Conventional Commits prefixes. `ci`, `docs`, `chore`, `build`, `refactor`, `style` and `test` entries are left out. The **Edge build** paragraph must stay on one line, because `promote.py` removes it by line.
- The version and publish jobs, and the builds of a release, run in the `release` environment, which only `main` may deploy to and which holds the signing secrets. Pull request builds have none, so they make no update packages and sign the macOS app ad hoc.

To force a bump or retry a failed release:

```sh
gh workflow run release.yml -f bump=minor   # auto, patch, minor or major
```

A commit that is already released is refused. A forced bump cannot change a reservation or overtake a newer commit's; use a new commit for that.

### Versions

`release_version.py` walks `main`'s first-parent history from the nearest published tag or draft, skipping docs-only commits, and gives each merge its own version in commit order. The `auto` bump is the highest one found in the commit message, the commits it merges and the bullets of a squash message:

| Conventional Commits marker | Bump |
| --- | --- |
| `!` after the type or scope, or a `BREAKING CHANGE:` or `BREAKING-CHANGE:` footer | major |
| `feat:` | minor |
| Anything else | patch |

CI writes the version into `tauri.conf.json` while building. Never bump the version fields in the repository.

Tags and installers carry the plain version. An Edge release's title also counts the Edge releases since Stable, such as `0.15.9-rc-3`, including lower versions that are still building, so overlapping releases get different numbers.

## Promoting to Stable

```sh
gh workflow run promote.yml                    # the newest Edge release
gh workflow run promote.yml -f version=0.9.3   # a chosen one
```

- Run it from `main`. It first chooses the release, then waits in the `stable` environment for the owner's approval. The waiting job is named after the version, and a release published meanwhile does not change it.
- Nothing is rebuilt. Published releases are immutable, so the existing `latest.json` is checked and reused, and only the title, notes and latest mark change.
- A draft, or a version that is not newer than Stable, is refused.
- Promotion then points the cask in [kerwincarpede/homebrew-tap](https://github.com/kerwincarpede/homebrew-tap) at the release's `.dmg`. This needs `HOMEBREW_TAP_TOKEN` (fine-grained, contents: write on the tap) in the `stable` environment. Without the token the release is still promoted and the cask is left alone.
- The cask is updated last. If that push fails, the run cannot be repeated, because the version is already Stable. Update `Casks/grab-it.rb` in the tap by hand.

## Updates in the app

- **Channels.** Stable reads `latest.json` from the release GitHub marks as latest; older copies have that endpoint built in through `tauri.conf.json`, so it must keep working. Edge asks GitHub's releases API for the highest published version that has a manifest, because releases can finish out of order and assets cannot be replaced. GitHub lists releases by the date of their commit, which is also the order of their versions, so the first page of ten that has one is enough. The whole list is 5 MB and grows.
- **Only a newer version is an update.** A copy that moves from Edge back to Stable waits until Stable passes its version.
- **Timing.** The first check waits 30 seconds after launch, so that it does not compete with starting up, and repeats every 6 hours. Development builds check only when asked.
- **Races.** `UpdateState::switches` counts channel changes. A check records its result only if the channel did not change while it ran, and runs again if it did. The `pending` lock orders a result against a switch. The channel cannot change during an install.
- **Quiet failures.** A failed background check restores the previous status. Only a check the user asked for opens the Updates dialog. An update found by itself shows only in the sidebar, on purpose: a pop-up would interrupt whatever is on the screen. A user who asks while a background check runs joins it: `UpdateState::asked` makes that check report like one of theirs. **Check for updates…** opens the window on the dialog (`MainView::Updates`), because a new window can miss the result's event, and the page asks for the status only once it is listening.
- **Silence.** A check or download that receives nothing for 30 seconds fails, so that the next check can run and the dialog gets its buttons back. There is no limit on the whole download, because a slow one still gets there.
- **Installing** first finishes a running recording, then downloads, and waits for any recording or export started meanwhile before it runs the installer (see [recording.md](architecture/recording.md#closing-while-something-is-unfinished)). If the Library window exists, even minimised, the target version is written to `update-library-restore.json` in the app data folder so that the new copy opens the Library again. This happens before the updater runs, because the Windows installer ends the process. An error clears the file, and a copy whose version does not match discards it at the next start. `--open` and the Welcome window take precedence over it.

### The manifest

- CI turns on `bundle.createUpdaterArtifacts` for releases. That gives the `.app.tar.gz` on macOS and the installers themselves elsewhere, each with a `.sig`.
- The publish job writes `latest.json` from the signatures once every platform is in, so that the builds cannot race to rewrite it. It refuses a release that lacks a platform.
- `changes` holds the user-facing entries of this release and up to 49 earlier ones, so that the update prompt can list everything since the installed version. GitHub writes a release's notes from the last one published, so releases that overlap name the same pull request twice. `changes` lists it only with the lowest version that has it.
- `install.sh` reads the same manifest. It is wrapped in `main()`, so a download that is cut short runs nothing. It keeps an installed copy that is newer than the manifest, such as one from Edge, because an older Grab-it cannot read a newer Library. It asks the app bundle on macOS and the package manager for a `.deb` or `.rpm`. An AppImage does not hold its version, so the app writes it to `version` in its data folder at each start (`note_appimage_version`). Copies that do not are judged by the format of `library.db`, which tells at least 0.20.3 from older ones. A package source that does not answer does not stop it: `apt` goes on with the lists it has, `dnf` is tried once more without such sources, and `zypper` reports that it skipped one with code 106, which counts as installed. The new copy is written beside the old one and then renamed over it. `/tmp` is often on another disk, where `mv` removes the old file before it copies, so a full disk would leave a cut-short app. On macOS it asks a running Grab-it to quit and waits up to ten minutes for it, because Grab-it first saves its recording (see [recording.md](architecture/recording.md#closing-while-something-is-unfinished)). If it is still open by then, nothing is changed.

### Keys that must not be lost

- **Updater key.** The app accepts only packages signed with the key whose public half is `plugins.updater.pubkey` in `tauri.conf.json`. The private half is `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. If it is lost, no installed copy can update again.
- **macOS certificate.** macOS ties Screen Recording and keychain permissions to the app's signature. An ad hoc signature belongs to one exact build, so every update would lose them. Releases are signed with a self-signed certificate (`MACOS_CERTIFICATE`, a base64 `.p12`, and `MACOS_CERTIFICATE_PASSWORD`), made once by `make_macos_signing_cert.sh` and valid for 20 years. A new certificate makes every user grant the permissions again.

Keep a backup of both. Tauri's `APPLE_CERTIFICATE` import accepts only certificates issued by Apple, so CI imports this one into a temporary keychain itself, passes its name as `APPLE_SIGNING_IDENTITY`, and fails if the app's designated requirement names a build hash. An `APPLE_SIGNING_IDENTITY` secret, for a paid certificate, takes precedence.

The installers have no paid certificate, so Gatekeeper and SmartScreen warn when they are first opened.

## Linux packages

- WebKitGTK plays recordings through GStreamer, and its H.264 and AAC decoders are separate packages. On Debian and Ubuntu so is the H.264 parser (`gstreamer1.0-plugins-bad`), without which WebKit plays no H.264 even when a decoder is there. The `.deb` and `.rpm` name them under `recommends` in `tauri.conf.json`: `apt`, `dnf` and `zypper` install them with Grab-it. The `.rpm` lists Fedora's and openSUSE's names together, because a recommended package that does not exist is skipped.
- They must not become `depends`. The updater installs with `dpkg -i` or `rpm -U`, which cannot fetch packages, so a new requirement would make updates fail on computers that lack it.
- The AppImage uses the decoders of the computer it runs on. Do not turn on `bundleMediaFramework`: it copies the build machine's GStreamer plugins, including its GPL build of ffmpeg's libraries, and Grab-it does not distribute ffmpeg.

## ffmpeg builds

Grab-it neither bundles nor hosts ffmpeg. It uses one that is already installed, or downloads a static LGPL build from [FFmpeg-Builds](https://github.com/FFmpeg-Builds/FFmpeg-Builds). How the app finds and checks one is in [recording](architecture/recording.md).

| Platform | Build |
| --- | --- |
| Linux x64, arm64 | `linux64-lgpl-8.1`, `linuxarm64-lgpl-8.1` (`.tar.xz`) |
| Windows x64, arm64 | `win64-lgpl-8.1`, `winarm64-lgpl-8.1` (`.zip`) |
| macOS | None; the user installs Homebrew's |

- All come from one release (`ffmpeg::RELEASE_URL`), and each archive's SHA-256 is compiled in (`ffmpeg::build_for`), so nothing fetched beside the archive has to be trusted.
- Pin only a month-end `autobuild-…` release. FFmpeg-Builds keeps those for about two years, and daily ones for about two weeks.
- The `pinned_builds_are_still_published` test fails when the pinned release is gone, which also stops releases.

To move to a newer build, copy each archive's name and checksum into `ffmpeg.rs`:

```sh
gh release list -R FFmpeg-Builds/FFmpeg-Builds
curl -sL https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/<tag>/checksums.sha256 \
  | grep -E 'n8\.1.*-(linux64|linuxarm64|win64|winarm64)-lgpl-8\.1\.'
```

**Licence.** Grab-it is MIT and runs ffmpeg as a separate program without linking it. It downloads only LGPL builds, straight from their publisher, so it does not distribute ffmpeg. An ffmpeg the user installed may be GPL, which is why `libx264` is tried when it is there.
