#!/usr/bin/env bash
set -eu
code=true
docs=false
installer=false
package=true
if [[ $GITHUB_EVENT_NAME == pull_request ]]; then
  git diff --no-renames --name-only -z HEAD^1 HEAD > "$RUNNER_TEMP/pr-paths"
  code=false
  package=false
  while IFS= read -r -d '' path; do
    case "$path" in
      src/grab-it/src-tauri/*) code=true ;;
      src/grab-it-docs/*|docs/*|*.md) ;;
      *) code=true ;;
    esac
    case "$path" in
      src/grab-it-docs/public/install.sh|.github/workflows/install.yml) installer=true ;;
    esac
    case "$path" in
      src/grab-it-docs/*|package-lock.json|.github/workflows/ci.yml|.github/workflows/docs.yml) docs=true ;;
    esac
    case "$path" in
      src/grab-it/src-tauri/src/bin/*) package=true ;;
      src/grab-it/src-tauri/src/*|src/grab-it/src-tauri/tests/*|src/grab-it/src-tauri/benches/*) ;;
      .github/scripts/*bench_report.py|.github/workflows/bench.yml|.github/workflows/docs.yml) ;;
      src/grab-it/src-tauri/*|.github/scripts/*|.github/workflows/*.yml|*/package.json|package.json|package-lock.json|dev-install.sh|.cargo/*|*/.cargo/*|.gitattributes)
        package=true ;;
    esac
  done < "$RUNNER_TEMP/pr-paths"
elif [[ $GITHUB_EVENT_NAME == workflow_dispatch && $MANUAL_PACKAGE == false ]]; then
  package=false
fi
echo "code=$code"
echo "docs=$docs"
echo "installer=$installer"
echo "package=$package"
