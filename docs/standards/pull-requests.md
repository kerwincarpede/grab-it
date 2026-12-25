# Branch and pull request standards

## Branches

- Name a branch `<type>/<issue>-<short-description>`, or `<type>/<short-description>` without an issue. The type is `feature`, `fix`, `ci` or `docs`: `feature/166-ocr-word-boxes`, `fix/duplicate-gtk-dep`.
- Branch from the latest `origin/main`, with one branch for each change.

## Pull requests

- One PR does one thing a user or developer would notice. Keep refactors out unless the feature needs them.
- Code, tests and docs ship together. A PR with nothing to test says why.
- Link the issue: `Closes #123`, or `Part of #123` when the work is split.
- List what changed in a few bullets a reviewer can check against the diff, and point at the part that most needs a careful look.
- Titles follow [writing.md](writing.md#pr-titles).

## Before merging

- Every check is green, including the native builds on all three platforms.
- A merged code PR is released straight away (see [releases](../releases.md)). Merge only what is ready for users.
- Never edit the version in `tauri.conf.json` or `Cargo.toml`. Releases set it.
